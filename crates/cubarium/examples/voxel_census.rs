//! Voxel census: does the seeded habitat last unattended?
//!
//! ```text
//! cargo run --release -p cubarium --example voxel_census -- 6 > runs/voxel-census-6h.csv
//! ```
//!
//! ```text
//! cargo run --release -p cubarium --example voxel_census -- 6 generated closed \
//!     > runs/voxel-census-generated-closed-6h.csv
//! ```
//!
//! Builds a world — the authored fixture by default, or the core's generator — seeds it
//! with the standard habitat, and steps the
//! coupled simulation for the given number of simulated hours (default 6). Every simulated
//! minute — 1,200 ticks at [`cubarium_voxel_fauna::TICK_HZ`] — it prints one CSV row to
//! stdout: the per-species stand counts, the per-species animal counts and mean body, the
//! per-founder-lineage counts and mean body, the four ledger birth/death counters, and the
//! total litter organic. The seed report goes to
//! stderr so it never mixes with the CSV.
//!
//! Every lineage runs its observation-only heuristic by default, as in the ambient run.
//! `policy=LINEAGE=FILE` explicitly installs a saved policy for that lineage.
//! A trailing `heuristic` argument is accepted as a legacy no-op:
//!
//! ```text
//! cargo run --release -p cubarium --example voxel_census -- 1 generated closed heuristic
//! ```
//!
//! `edit=FILE.toml` applies a scenario file's world edits (thin, populate, place, remove,
//! paint, clear: `cubarium_voxel_sim::edit::Scenario`) after founding or `load=`, before the
//! first tick, and reports each applied and refused entry on stderr.
//!
//! `colonists=FILE.toml` [`colonists_out=FILE`] (COLONIST-BODY, `examples/support/colonists.rs`)
//! places colonists with the god tool near the lake at the spec's minute and writes one row
//! per colonist per minute (alive, energy, what it ate, sleep, flights) and a summary.
//! **The grown-world cache** (QUICK-CKPT, `cubarium_voxel_sim::grown`): a `config=` run with
//! `colonists=` whose `at_min` is inside the run takes its grown world from
//! `ROOT/<config content hash>-seed<seed>-m<at_min>/world` (ROOT `grown_cache=DIR`, else
//! `$CUB_GROWN_CACHE`, else the main checkout's `runs/checkpoints/grown`; `grown_cache=off`
//! for none). A hit loads it and starts at `at_min`, running the colonists' minute hooks
//! before its first row as the grown run does at that minute, and ends at the same minute
//! (`HOURS` counts from founding either way); a miss or a refused entry founds and grows in-process and saves the
//! world at `at_min`, before the colonists come. Only on the quicks' own arguments: any
//! argument that shapes the world or the run beyond them turns it off, said on stderr.
//! **Dawn arrival** (QUICK-CKPT): with `colony_quick=` and `colonists=`, the colonists arrive
//! at the first dawn at or after `at_min` on the world's day clock
//! (`cubarium_voxel_sim::grown::first_dawn_min`; an `arrival:` line on stderr), and the run
//! is lengthened by the wait, so the window after arrival keeps its length.
//! `colony=FILE.toml` runs the P1 scripted colony manager (spawn, blueprints, grants, greedy
//! designations); its `settlement_*` columns join the main census CSV. See
//! `support/colony_manager.rs` for the spec and tally-window semantics.
//! `harvest=FILE.toml` [`harvest_out=FILE`] runs the scripted harvester
//! (`examples/support/harvest.rs`, HARVEST-PROBE): each simulated minute, before its row, it
//! fells stands, strips fruit, hauls dead wood, hunts bodies or pumps the aquifer at the
//! spec's rates, books every amount as an export, and writes one `harvest.csv` row.
//!
//! `save=<dir>` [`save_min=<m>`] writes the whole run once, at sim minute `m` (default:
//! the run's last whole minute); each `save_also=<dir>@<m>` beside it (repeatable) writes
//! one more, at minute `m`, into its own directory. Each is written as the three layers'
//! own always-fresh envelopes —
//! `world.bin`, `flora.bin`, `fauna.bin` — plus `minute`: the same directory
//! `voxel_dense` writes and reads. `load=<dir>` starts from such a directory instead of
//! founding a world: the founders' drivers are re-installed and the senses re-settled,
//! as the host does at start, and the rows continue from the saved minute. A stale
//! envelope is refused by the layer's own loader. The generation arguments (`preset=`,
//! `config=`, `seed=`, `generated`, `closed`, `nofauna`) are refused beside `load=`.
//! `refound=1` beside `load=` loads a save whose animal layer this build cannot read, its
//! animals re-founded (`cubarium_voxel_sim::saved::load_refounding`, the report on stderr).
//! `set=flora.…` / `set=fauna.…` beside `load=` change the saved run's own plant and
//! animal configs (not the code defaults), the drivers re-installed on the result; a
//! plant value is in its authored unit and rescaled to the world's cell size exactly as on
//! a fresh run, and the resolved set goes to `params.toml` as below. `set=world.…` is
//! refused: the save fixes the world, climate and day clock included. A rate changed on a
//! branch from a save shows a transient away from the save's state first, not the new
//! rate's equilibrium — an arm about the equilibrium is founded under its own config.
//! Saved-start water probes alone may use `water_sleep=on|off`,
//! `water_deadband=CELLS` and `water_backend=cpu|gpu`: these call the world setters.
//! The settings are written into the resolved parameter set and subsequent checkpoints.
//!
//! ```text
//! cargo run --release -p cubarium --example voxel_census -- 6 preset=default save=runs/h6
//! cargo run --release -p cubarium --example voxel_census -- 1 load=runs/h6 threads=16
//! ```
//!
//! Predation (P1, `design/predation-and-flight-2026-09-28.md`): a fresh world is founded
//! with its lanternjaw **egg bank**; `eggbank=off` founds the same world without it (the
//! control arm), and `introduce=lanternjaw:N` adds N adult lanternjaws where the prey
//! live once the world is founded. The rows carry the predation columns at the end.
//!
//! ```text
//! cargo run --release -p cubarium --example voxel_census -- 8 preset=small seed=1 heuristic
//! cargo run --release -p cubarium --example voxel_census -- 8 preset=small seed=1 heuristic eggbank=off
//! ```
//!
//! `set=PATH=VALUE` (repeatable) sets one parameter by its registry path over the arm's
//! world and the default plant and animal configs
//! (`design/ecology-parameter-registry-2026-09-28.md`; `cargo run -p cubarium-voxel-sim
//! --example params` lists every path). The run's resolved set is written as
//! `params.toml` into the `save=` directory, and to `params=<file>` when given — beside
//! the CSV the run's stdout is redirected to.
//!
//! `genome=FILE` (a search file, `config/training/search/*.toml`) with `gene=NAME=VALUE`
//! (repeatable, an expanded gene name such as `upkeep@frondgrazer`; unnamed genes stay at
//! their file value, x1 by default) decodes the genome over the arm's own configs — the
//! `config=` file's tables on a fresh run, the save's configs beside `load=` — and applies
//! the changed leaves as `set=`s ahead of the explicit ones (`genome_sets`). `expand=OUT`
//! writes the expanded genome (with those values) to `OUT`, prints its `set=` lines on
//! stdout and exits without running: what `scripts/studies/eco_search.py` reads.
//!
//! `gap=off` turns the climate's dry gap off on a `preset=` or `config=` arm.
//! `--weather-log FILE` writes one CSV row per rain event that ends during the run (start
//! and end tick, mode, cause, RH, °C and day phase at the start, seconds since the
//! previous event, volume, and the moisture `M` at the start), and the run ends with a `weather:` line on stderr: events per
//! mode, forced starts, gap-blocked draws per mode, strikes, rain by mode and by quarter
//! of the day, and the highest RH, all over the run alone. The rows gain the weather's
//! own columns (`temp_c` … `day_phase`, `stream_m3_s`, `moist`;
//! `design/handoffs/voxel-weather-2026-09-24.md`).
//!
//! `vitals=DIR` opts into `vitals.csv`, `plants_vitals.csv`, `life.csv` and `meta.json`
//! in DIR. Activity is sampled each simulated second; life transitions and 3-D path
//! length are polled each tick. `stuck_window_min=N` defaults to 5 simulated minutes and
//! `stuck_body_lengths=N` defaults to 1 current body length; `stuck_dump=FILE` (debug)
//! writes one row per exposed body per minute with its window's states, steer sources and
//! latches (`vitals::STUCK_DUMP_HEADER`). The stuck rule, the two
//! energy readouts (`survivor_stock_change_per_body_hour`, `cohort_energy_change`),
//! `delivered_bl_per_s` and the ring-wrapped distances are defined in
//! `cubarium_observatory::vitals`. Activity shares overlap (e.g. moving and fleeing);
//! denominators are awake individual-seconds. Fractional final minutes get an endpoint
//! row. The census rows (stdout) always start with the run's own start minute: 0 on a
//! founding, the load minute on `load=` or `resume=`, before any tick.
//!
//! Fullness keeps its pooled columns and appends `fullness_p10_STAGE`,
//! `fullness_p50_STAGE`, `n_fullness_STAGE`, `starving_n_STAGE` for rider, pup,
//! juvenile and adult, classified by `query::stage_of` at each minute. Stage fields
//! are empty without living bodies. `starving_fullness=N` (default 0.05) counts
//! reserve / reserve capacity strictly below N; it is a diagnostic, not a rule.
//!
//! **Segments.** Every row of the three CSVs carries `segment`: 0 for a fresh founding,
//! 1 for a `load=` branch, and the previous segment + 1 for each `resume=`.
//! - A founding or `load=` starts the files fresh and writes a row at its start minute.
//! - `resume=` continues the same files: it first drops every row the checkpoint at the
//!   resume minute `m` does not hold (minute rows after `m`; `life.csv` deaths after `m`
//!   and living rows last seen after `m` — a crash may have written past the
//!   checkpoint), then appends without a second header. The previous segment's row at
//!   `m` (it carries the minute before) is kept and the resumed segment does not repeat
//!   it, so every minute appears once.
//! - Histories do not cross a boundary: bodies alive at a load or resume start new
//!   `origin=observed` life rows with their own `id`, so a reducer joins the segments by
//!   `id`. A segment that ended cleanly wrote its living rows (`alive=true`) at its end
//!   minute; one that crashed did not, and its living bodies' earlier meals, path and
//!   activity are lost. Stuck windows restart at a boundary.
//! - `meta.json` (rewritten at each start and end): the world's `voxel_m`, `width`,
//!   `depth`, `height`, `ring_m` (x circumference), `seed`, the current `segment`, its
//!   `minute_start`/`minute_end` (planned, then actual), the binary's `git_commit`, and
//!   `segments`, one entry per segment kept (kind found/load/resume).
//!
//! `overlap=0` runs the chained tick instead of the overlapped one (`SimConfig::overlap`),
//! and `ab=MIN` flips between the two every simulated minute from minute `MIN` on, so the
//! two ticks are timed on one world. `modes=c,6:6,5:1` makes that rotation a list: `c` is
//! the chained tick and `W:B` the overlapped one with `W` water and `B` plant-and-animal
//! workers (`cubarium_voxel_sim::set_overlap_split`). Every minute a `phases:` line on
//! stderr gives that minute's milliseconds per tick by phase.

//! `drift=FROM:TO` measures a run-local window in absolute sim-minutes (rounded to
//! ticks); `drift_out=PATH` also writes JSON. Out-of-run windows are refused. An
//! early staged stop clips and flags the window. Recruits are live births and
//! hatchings, excluding eggs laid, independence and maturity. Energy is the ledger's
//! organic-equivalent surplus per body-hour; fullness pools 1 Hz body samples.

#[path = "support/census_drift.rs"]
mod census_drift;
#[path = "support/harvest.rs"]
mod harvest;
#[path = "support/colonists.rs"]
mod colonists;
#[path = "support/colony_quick.rs"]
mod colony_quick;
#[path = "support/gather_quick.rs"]
mod gather_quick;
#[path = "support/wood_meat_quick.rs"]
mod wood_meat_quick;
#[path = "support/colony_manager.rs"]
mod colony_manager;
#[path = "support/sp_shredder_probe.rs"]
mod sp_shredder_probe;

use cubarium::voxel::VoxelConfig;
use cubarium::voxel::habitat;
use cubarium::voxel::{install_founders_with, policy_args};
use cubarium::voxel::scene;
use cubarium_voxel_sim::staged;
use cubarium_voxel::{Command as WorldCommand, World};
use cubarium_voxel_fauna::{
    Departure, Fauna, Founder, Senses, Species as Beast, TICK_HZ,
};
use cubarium_voxel_flora::{Flora, Species as Plant};
use cubarium_voxel_sim::params::{Layers, Params};
use cubarium_voxel_sim::{Sim, SimConfig};
use cubarium_observatory::vitals::{self, Options as VitalsOptions, Recorder as VitalsRecorder};
use std::io::Write;

/// One simulated minute, in ticks: 60 s at the fixed tick rate.
const TICKS_PER_MIN: u64 = 60 * TICK_HZ as u64;

/// The closed budget's shower rate: the rain rate the retired flora study harness ran
/// on. An experiment condition.
const HARNESS_RAIN_M_PER_S: f64 = 0.0002;
/// Evaporation for the closed budget: half the shower rate. It has to be **under** the
/// shower rate or a falling drop is lifted again in the same tick — `evaporate` runs
/// right after `rain` — and no rain ever reaches the soil. An experiment condition, not
/// a model default, and the same one `cubarium-voxel`'s `water_cycle` example uses.
const CLOSED_EVAPORATION_M_PER_S: f64 = 0.0001;

/// The species whose deaths by cause the rows carry: the turf, the pad and the two
/// woody species the contest is about.
const CONTEST_SPECIES: [Plant; 4] = [Plant::Springturf, Plant::Velvetpad, Plant::Lanternberry, Plant::Vaulttree];

/// First seed a `preset=` arm offers the host's lake gate; `seed=N` for another. The
/// host draws at random, and an arm has to be re-runnable.
const PRESET_SEED_BASE: u64 = 1;

/// The rows' patch columns count patches of at least this many faces
/// (`meadow_patch_min_faces=`): 25, a five-by-five lawn. A readout knob, not a sim one.
const MEADOW_PATCH_MIN_FACES: usize = 25;

/// The plants whose connected patches the rows carry (MEADOW-3,
/// [`cubarium::voxel::patches`]): the meadow, the groves and the forest.
const PATCH_SPECIES: [(Plant, &str); 3] = [(Plant::Springturf, "meadow"), (Plant::Lanternberry, "grove"), (Plant::Vaulttree, "forest")];

/// With the ground-cover field on (GROUNDCOVER-2, plan 3.4), a face counts as held for a
/// patch when its field cover of the patch species is at least this. A readout number, not
/// a sim one: half a face.
const FIELD_PATCH_COVER_MIN: f64 = 0.5;

/// Arguments that only shape a fresh world: `resume=` leaves them out (the checkpoint
/// carries the world). A bare word matches exactly; `k=` matches a prefix.
const FOUNDING_ONLY: &[&str] = &[
    "preset=", "config=", "seed=", "generated", "closed", "nofauna", "set=", "eggbank=", "introduce=", "world=",
    "gap=", "night=", "still", "save=", "save_min=", "save_also=", "params=", "genome=", "gene=", "expand=",
    "edit=", "grown_cache=", "refound=",
];

/// The arguments the grown-world cache allows besides `HOURS`: the colony quicks' own. Any
/// other may shape the world or the run before the colonists come, so it turns the cache off.
const GROWN_CACHE_ARGS: &[&str] = &[
    "config=", "seed=", "threads=", "colonists=", "colonists_out=", "colony_quick=", "run=", "check_min=",
    "segment_min=", "keep=", "grown_cache=", "vitals=", "stuck_window_min=", "stuck_body_lengths=",
    "starving_fullness=", "heuristic",
];

/// The grown-world cache for this run (QUICK-CKPT, module doc), or why there is none.
fn grown_cache(args: &[String], seed: u64, hours: f64) -> Result<cubarium_voxel_sim::grown::Cache, String> {
    let arg = |k: &str| args.iter().find_map(|a| a.strip_prefix(k));
    if arg("grown_cache=") == Some("off") {
        return Err("grown_cache=off".into());
    }
    let config = arg("config=").ok_or("no config=")?;
    let spec = arg("colonists=").ok_or("no colonists=")?;
    if let Some(other) = args.iter().skip(2).find(|a| !GROWN_CACHE_ARGS.iter().any(|k| a.starts_with(k))) {
        return Err(format!("{other} shapes the run"));
    }
    let at_min = std::fs::read_to_string(spec)
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("at_min").and_then(toml::Value::as_integer))
        .ok_or_else(|| format!("{spec}: no at_min"))? as u64;
    if at_min == 0 || hours * 60.0 <= at_min as f64 {
        return Err(format!("the colonists come at minute {at_min}, nothing to grow before a run of {hours} h"));
    }
    let text = std::fs::read(config).map_err(|e| format!("{config}: {e}"))?;
    let root = match arg("grown_cache=") {
        Some(dir) => std::path::PathBuf::from(dir),
        None => cubarium_voxel_sim::grown::default_root(std::path::Path::new(config))
            .ok_or_else(|| format!("{config} is in no repository; give grown_cache=DIR"))?,
    };
    Ok(cubarium_voxel_sim::grown::Cache::new(root, &text, seed, at_min))
}

fn main() {
    // FAUNA-TRIM: this tool reads the fine clocks (spots, rules, act stages), which are opt-in.
    cubarium_voxel::profile::set_fine(true);
    let raw: Vec<String> = std::env::args().collect();
    // FAUNA-GROW: `CUB_ORACLE=1` runs the indexed queries' equality checks (measurement).
    cubarium_voxel::profile::oracle::set(std::env::var("CUB_ORACLE").is_ok_and(|v| v == "1"));
    // `resume=DIR` continues a staged run from its latest checkpoint
    // (`cubarium_voxel_sim::staged`).
    let args = staged::resume_args(&raw, FOUNDING_ONLY).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        !args.iter().any(|a| {
            a.starts_with("water_sleep=") || a.starts_with("water_deadband=") || a.starts_with("water_backend=")
        }) || args.iter().any(|a| a.starts_with("load=")),
        "water_sleep=, water_deadband= and water_backend= require load=; fresh arms use config= or set="
    );
    // Training, search and experiment runs take the coarse water (`water_every=`).
    cubarium_voxel_sim::experiment_args(&args);
    let stage = staged::StageConfig::from_args(&args).unwrap_or_else(|e| panic!("{e}"));
    let stage = stage.map(|cfg| (cfg, args.clone()));
    // `threads=N`: this run's share of the machine. The gate runs many of these side by
    // side; without it each takes every core (`cubarium_voxel::set_thread_override`).
    if let Some(n) = args
        .iter()
        .find_map(|a| a.strip_prefix("threads=").and_then(|s| s.parse().ok()))
    {
        cubarium_voxel::set_thread_override(n);
    }
    // `policy=<lineage>=<file>` explicitly replaces that lineage's default heuristic.
    let policies = policy_args(&args).expect("policy=<lineage>=<file>");
    let drift = census_drift::Config::parse(&args).unwrap_or_else(|e| panic!("{e}"));
    let hours: f64 = args.get(1).map_or(6.0, |a| {
        a.parse()
            .expect("usage: voxel_census [HOURS] [authored|generated] [open|closed] [heuristic]")
    });
    let generated = args.iter().any(|a| a == "generated");
    let closed = args.iter().any(|a| a == "closed");
    // `preset=<small|default|wide>` is the landscape arm: the world `cubarium voxel`
    // builds with no TOML for that preset, not the world this file builds for itself.
    // Same construction as `voxel_founder_autopsy`'s arm, on purpose.
    let preset: Option<&'static cubarium_voxel::Preset> = args
        .iter()
        .find_map(|a| a.strip_prefix("preset="))
        .map(|name| {
            cubarium_voxel::Preset::find(name).unwrap_or_else(|| {
                let known: Vec<&str> = cubarium_voxel::PRESETS.iter().map(|p| p.name).collect();
                panic!("no landform preset is called {name:?}; the shipped ones are {known:?}")
            })
        });
    let seed_base: u64 = args
        .iter()
        .find_map(|a| a.strip_prefix("seed=").and_then(|s| s.parse().ok()))
        .unwrap_or(PRESET_SEED_BASE);
    // `heuristic` remains accepted as a legacy no-op; explicit policies win.
    // `pin=B`: the overlapped tick's plant and animal leg on the last `B` physical cores,
    // the water on the rest (`chiplet::split_overlap_pools`). Measurement.
    if let Some(b) = args
        .iter()
        .find_map(|a| a.strip_prefix("pin=").and_then(|s| s.parse().ok()))
    {
        cubarium::voxel::chiplet::split_overlap_pools(b)
            .expect("pin=B needs more than B physical cores");
    }
    let mut timing = Timing {
        grown_store: None,
        grown_start: false,
        arrive_at_dawn: args.iter().any(|a| a.starts_with("colony_quick=")) && args.iter().any(|a| a.starts_with("colonists=")),
        drift,
        vitals: args.iter().find_map(|a| a.strip_prefix("vitals=")).map(|dir| {
            let number = |name: &str, default: f64| {
                args.iter().find_map(|a| a.strip_prefix(name))
                    .map_or(default, |v| v.parse().expect("vitals option needs a number"))
            };
            // The defaults are `VitalsOptions::default()`, which the Godot session's
            // recorder runs with too.
            let d = VitalsOptions::default();
            (dir.to_string(), VitalsOptions {
                stuck_window_min: number("stuck_window_min=", d.stuck_window_min),
                stuck_body_lengths: number("stuck_body_lengths=", d.stuck_body_lengths),
                starving_fullness: number("starving_fullness=", d.starving_fullness),
            })
        }),
        policies: policies.clone(),
        patch_min: args
            .iter()
            .find_map(|a| a.strip_prefix("meadow_patch_min_faces="))
            .map_or(MEADOW_PATCH_MIN_FACES, |v| v.parse().expect("meadow_patch_min_faces=N")),
        weather_log: args
            .iter()
            .position(|a| a == "--weather-log")
            .map(|i| args.get(i + 1).expect("--weather-log FILE").clone()),
        overlap: args
            .iter()
            .find_map(|a| a.strip_prefix("overlap="))
            .map(|v| v != "0"),
        ab_from_min: args
            .iter()
            .find_map(|a| a.strip_prefix("ab=").and_then(|s| s.parse().ok())),
        nice_water: args
            .iter()
            .find_map(|a| a.strip_prefix("nice_water=").and_then(|s| s.parse().ok())),
        modes: args
            .iter()
            .find_map(|a| a.strip_prefix("modes="))
            .map_or_else(
                || vec![None, Some(None)],
                |list| {
                    list.split(',')
                        .map(|m| {
                            if m == "c" {
                                return None;
                            }
                            let (w, b) = m.split_once(':').expect("a mode is c or W:B");
                            Some(Some((w.parse().expect("W"), b.parse().expect("B"))))
                        })
                        .collect()
                },
            ),
        edit: args.iter().find_map(|a| a.strip_prefix("edit=")).map(str::to_string),
        harvest_args: args.iter().filter(|a| a.starts_with("harvest=") || a.starts_with("harvest_out=")).cloned().collect(),
        colonist_args: args.iter().filter(|a| a.starts_with("colonists=") || a.starts_with("colonists_out=") || a.starts_with("colony_quick=") || a.starts_with("colony=")).cloned().collect(),
        segment_kind: if staged::resumed(&args) {
            SegmentKind::Resume
        } else if args.iter().any(|a| a.starts_with("load=")) {
            SegmentKind::Load
        } else {
            SegmentKind::Found
        },
    };
    let save = SaveAt::from_args(&args);
    // `set=PATH=VALUE`: the parameter layers over each arm's world and the default plant
    // and animal configs; the resolved set goes beside the run's output.
    let sets: Vec<String> = args
        .iter()
        .filter_map(|a| a.strip_prefix("set=").map(str::to_string))
        .collect();
    let params_file = args.iter().find_map(|a| a.strip_prefix("params="));
    let genome = genome_args(&args);
    let expand = args.iter().find_map(|a| a.strip_prefix("expand=")).map(str::to_string);
    // `config=<path>`'s own `[flora]` / `[fauna]` tables (a preset's founding table, say),
    // under the `set=`s, exactly as `cubarium voxel` reads that file.
    let file_tables: Option<toml::Table> =
        args.iter().find_map(|a| a.strip_prefix("config=")).map(|p| {
            let cfg = cubarium::voxel::load_config(std::path::Path::new(p))
                .unwrap_or_else(|e| panic!("config {p:?}: {e}"));
            let mut file = toml::Table::new();
            if !cfg.sim.flora.is_empty() {
                file.insert("flora".into(), toml::Value::Table(cfg.sim.flora));
            }
            if !cfg.sim.fauna.is_empty() {
                file.insert("fauna".into(), toml::Value::Table(cfg.sim.fauna));
            }
            file
        });
    let write_params = |params: &Params| {
        let mut written = Vec::new();
        if let Some(s) = &save {
            written.push(params.write_beside(&s.dir).map(|p| p.display().to_string()));
        }
        if let Some(file) = params_file {
            written.push(
                params
                    .to_toml()
                    .and_then(|t| std::fs::write(file, t).map_err(|e| e.to_string()))
                    .map(|()| file.to_string()),
            );
        }
        for w in written {
            match w {
                Ok(path) => eprintln!("parameters in {path}"),
                Err(e) => eprintln!("could not write the parameter set: {e}"),
            }
        }
    };
    // The genome's `set=`s over a fresh arm: decoded over the `config=` file's tables
    // and any `set=world.*` clock/scaling overrides.
    let fresh_genome_sets = |world: cubarium_voxel::Config| -> Vec<String> {
        let Some((text, genes)) = &genome else { return Vec::new() };
        let world_sets: Vec<String> = sets
            .iter()
            .filter(|s| s.trim_start().starts_with("world."))
            .cloned()
            .collect();
        let base = Params::resolve_over(
            Params { world, ..Params::defaults() },
            &Layers { file: file_tables.clone(), sets: world_sets, ..Layers::default() },
        )
        .unwrap_or_else(|e| panic!("the parameter set: {e}"));
        genome_or_expand(&base, text, genes, expand.as_deref())
    };
    if expand.is_some() && !args.iter().any(|a| a.starts_with("load=")) {
        fresh_genome_sets(cubarium_voxel::Config::default());
        unreachable!("expand= exits");
    }
    let resolve = |world: cubarium_voxel::Config| -> Params {
        let mut all = fresh_genome_sets(world.clone());
        all.extend(sets.iter().cloned());
        let params = Params::resolve_over(
            Params {
                world,
                ..Params::defaults()
            },
            &Layers {
                file: file_tables.clone(),
                sets: all,
                ..Layers::default()
            },
        )
        .unwrap_or_else(|e| panic!("the parameter set: {e}"));
        write_params(&params);
        params
    };
    if let Some(dir) = args.iter().find_map(|a| a.strip_prefix("load=")) {
        let (mut sim, minute0, summary_start) = load_run(
            std::path::Path::new(dir),
            &args,
            &policies,
            &sets,
            genome.as_ref(),
            expand.as_deref(),
            &write_params,
        );
        run(&mut sim, hours, minute0, save.as_ref(), &timing, stage, &summary_start);
        return;
    }
    // QUICK-CKPT: the grown world from the cache, or grow it here and save it at its minute.
    match grown_cache(&args, seed_base, hours) {
        Err(why) if args.iter().any(|a| a.starts_with("colonists=")) => eprintln!("grown world: cache off ({why})"),
        Err(_) => {}
        Ok(cache) => {
            let driven_by_policy = cubarium::voxel::policy_founders(&policies);
            match cache.lookup(&driven_by_policy) {
                cubarium_voxel_sim::grown::Lookup::Loaded(saved) => {
                    eprintln!("grown world: loaded {} (minute {})", cache.path().display(), saved.minute);
                    let summary_start = SummaryStart {
                        fauna: *saved.fauna.view().ledger,
                        flora: saved.flora.view().ledger.clone(),
                        loaded: true,
                    };
                    let (world, flora, mut fauna, minute) = (saved.world, saved.flora, saved.fauna, saved.minute);
                    install_founders_with(&mut fauna, &policies).expect("the explicit founder policies validate");
                    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::experiment());
                    timing.segment_kind = SegmentKind::Load;
                    timing.grown_start = true;
                    let rest = hours - minute as f64 / 60.0;
                    run(&mut sim, rest, minute, save.as_ref(), &timing, stage, &summary_start);
                    return;
                }
                cubarium_voxel_sim::grown::Lookup::Missing => {
                    eprintln!("grown world: none at {}; growing it to minute {}", cache.path().display(), cache.minute());
                    timing.grown_store = Some((cache, None));
                }
                cubarium_voxel_sim::grown::Lookup::Refused(why) => {
                    eprintln!("grown world: refused ({why}); regrowing to minute {}", cache.minute());
                    timing.grown_store = Some((cache, Some(why)));
                }
            }
        }
    }
    let nofauna = args.iter().any(|a| a == "nofauna");
    // `eggbank=off`: the predation control arm, the same world with no egg bank.
    let egg_bank = !args.iter().any(|a| a == "eggbank=off");
    // The founding table: each lineage's `founding_count` in the arm's resolved animal
    // config (the code default, a `config=` file's `[fauna.founders.<lineage>]`, a `set=`).
    let founder_counts = |fauna: &cubarium_voxel_fauna::FaunaConfig| {
        if nofauna {
            [0; Founder::COUNT]
        } else if egg_bank {
            fauna.founder_counts()
        } else {
            fauna.founder_counts_without_egg_bank()
        }
    };
    // `introduce=lanternjaw:N`: N adult lanternjaws where the prey live, after founding.
    let introduce: usize = args
        .iter()
        .find_map(|a| a.strip_prefix("introduce=lanternjaw:"))
        .map_or(0, |n| n.parse().expect("introduce=lanternjaw:N"));
    let introduce_into = |world: &World, flora: &Flora, fauna: &mut Fauna| {
        if introduce > 0 {
            match habitat::introduce_lanternjaws(world, flora, fauna, introduce) {
                Ok(ids) => eprintln!("introduced {} adult lanternjaws", ids.len()),
                Err(why) => eprintln!("introduce=lanternjaw:{introduce} refused — {why}"),
            }
        }
    };
    // `world=<file>` starts from a live host's world snapshot (terrain and water only), and
    // seeds it the way `cubarium voxel` seeds a resumed world: pre-roll without the opening
    // shower, then the standard habitat.
    if let Some(path) = args.iter().find_map(|a| a.strip_prefix("world=")) {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("world {path}: {e}"));
        let mut world = World::load(&bytes).unwrap_or_else(|e| panic!("load world: {e:#}"));
        let params = resolve(world.config().clone());
        let mut flora = Flora::new(params.flora_for_world());
        let mut fauna = Fauna::new(params.fauna.clone());
        let pre = habitat::pre_roll(&mut world, false);
        let seeded =
            habitat::seed_pre_rolled(&mut world, &mut flora, &mut fauna, &pre, founder_counts(&params.fauna));
        eprintln!(
            "scene: world {path} ({}x{}x{} at {} m, tick {}); seeded stands={} animals={}",
            world.config().width,
            world.config().height,
            world.config().depth,
            world.config().voxel_m,
            world.tick(),
            seeded.stands,
            seeded.animals()
        );
        install_founders_with(&mut fauna, &policies).expect("the explicit founder policies validate");
        introduce_into(&world, &flora, &mut fauna);
        let mut sim = Sim::ambient(world, flora, fauna, SimConfig::experiment());
        run(&mut sim, hours, 0, save.as_ref(), &timing, stage, &SummaryStart::default());
        return;
    }
    // `config=<path>` is a landscape arm from a host TOML (the Tachyon terrarium, say),
    // founded exactly like a preset arm. `nofauna` seeds no founders: the plants alone.
    let file_arm: Option<(String, cubarium_voxel::Config)> = args
        .iter()
        .find_map(|a| a.strip_prefix("config="))
        .map(|p| {
            let cfg = cubarium::voxel::load_config(std::path::Path::new(p))
                .unwrap_or_else(|e| panic!("config {p:?}: {e}"));
            (p.to_string(), cfg.sim.world)
        });
    let arm: Option<(String, cubarium_voxel::Config)> =
        file_arm.or_else(|| {
            preset.map(|p| {
                // `still`: the live-training world's water (`live::world::still_water`).
                if args.iter().any(|a| a == "still") {
                    (
                        format!("{} (still)", p.name),
                        cubarium_search::es::voxel::live::world::still_water(p.config()),
                    )
                } else {
                    (p.name.to_string(), p.config())
                }
            })
        });
    let cfg = VoxelConfig::default();
    // `gap=off`: the climate's dry gap at 0 / 0, so every natural start is the weather's
    // own (WX1's gap-off arms).
    let gap_off = args.iter().any(|a| a == "gap=off");
    if let Some((arm_name, mut arm_config)) = arm {
        // `night=F`: the plant night factor, `[world.day] plant_night_factor` (WX3 round 4).
        if let Some(f) = args
            .iter()
            .find_map(|a| a.strip_prefix("night=").and_then(|s| s.parse::<f64>().ok()))
        {
            arm_config.day.plant_night_factor = f;
            eprintln!("plant_night_factor {f}");
        }
        if gap_off {
            arm_config.climate.dry_gap_min_s = 0.0;
            arm_config.climate.dry_gap_max_s = 0.0;
        }
        assert!(!generated, "a preset arm builds its own world");
        // The host's founding loop, verbatim: lake gate, pre-roll with the opening
        // shower, seeding and the acceptance check, with placement retries on settled
        // water and the experiment's water stride already in force. The world
        // comes back already seeded.
        let params = resolve(arm_config);
        let arm_config = params.world.clone();
        let founding_started = std::time::Instant::now();
        let founded = cubarium_voxel_sim::found::found_with_water_every(
            &arm_config,
            &cubarium::voxel::LayerConfig::new(&params, arm_config.voxel_m),
            founder_counts(&params.fauna),
            cubarium::voxel::Seeds::from(seed_base),
            false,
            SimConfig::experiment().water_every,
        );
        eprintln!("founded in {:.1} s", founding_started.elapsed().as_secs_f64());
        if let Some(why) = &founded.terrain_rejection {
            // A rejected terrain carries no founders: stop rather than census an empty world.
            eprintln!("terrain rejected: {why}");
            std::process::exit(3);
        }
        let (world, flora, mut fauna, seeded) =
            (founded.world, founded.flora, founded.fauna, founded.seeded);
        eprintln!(
            "scene: preset {} ({}x{}x{} at {} m, seed {}, {} lake / {} habitat rejected, {})",
            arm_name,
            world.config().width,
            world.config().height,
            world.config().depth,
            world.config().voxel_m,
            founded.seed,
            founded.lake_rejected,
            founded.habitat_rejected,
            if founded.accepted { "accepted" } else { "NOT accepted" },
        );
        eprintln!(
            "seeded: stands={} logs={} litter_tiles={} founders={:?} animals={} \
             lanternjaw_eggs={}{} land_m2={:.1} land_scale={:.3} wanted={:?} shortfall={:?}",
            seeded.stands,
            seeded.logs,
            seeded.litter_tiles,
            seeded.founders,
            seeded.animals(),
            seeded.founding_eggs,
            seeded
                .founding_bank_refused
                .as_ref()
                .map_or(String::new(), |why| format!(" (no egg bank: {why})")),
            seeded.land_m2,
            seeded.land_scale,
            seeded.wanted,
            seeded.shortfall,
        );
        // ROCK-FOUNDERS: each plant's habitat at founding (faces its gates pass), the part of
        // it still free on its turn, the founders it asked for (STONECUSHION-2) and the
        // founders placed.
        eprintln!(
            "founding by species (eligible/free/asked/founders): {}",
            cubarium_voxel_flora::Species::ALL
                .iter()
                .map(|s| {
                    let i = s.index();
                    format!(
                        "{} {}/{}/{}/{}",
                        s.name(),
                        seeded.eligible_by_species[i],
                        seeded.pool_by_species[i],
                        seeded.asked_by_species[i],
                        seeded.stands_by_species[i]
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        );
        // `water_report` (FOUNDING-FAST-B): the founded water in one line, both founding
        // modes alike. Reads every pool, which is slow on the large worlds; off by default.
        if args.iter().any(|a| a == "water_report") {
            let pr = seeded.pre_roll;
            let lake = cubarium_voxel::hydrate::lake(&world);
            let pools = cubarium_voxel::hydrate::pools(&world);
            let v = world.view();
            eprintln!(
                "founding water: mode={:?} founded_s={:.1} preroll_ticks={} tick={} shower_ticks={} lake_rest_ticks={} \
                 poured_m3={:.5} flood_faces={} stream_faces={} lake_m3={:.4} lake_level_y={} lake_visible_m2={:.2} \
                 pools={} legible_pools={} tier_pools={} pooled_m3={:.4} pore_m3={:.4} aquifer_m3={:.4} \
                 atmosphere_m3={:.4} total_m3={:.4} residual={:.3e} land_m2={:.1}",
                world.config().founding.water_preroll,
                founding_started.elapsed().as_secs_f64(),
                pr.ticks,
                world.tick(),
                pr.shower_ticks,
                pr.lake_rest_ticks,
                pr.poured_m3,
                pr.flood_faces,
                pr.stream_faces,
                lake.volume_m3,
                lake.level_y,
                lake.visible_m2,
                pools.len(),
                pools.iter().filter(|p| p.legible).count(),
                cubarium_voxel::hydrate::tier_pools(&pools, lake.level_y),
                world.pooled_m3(),
                world.pore_m3(),
                v.aquifer_m3,
                world.atmosphere_m3(),
                v.total_water_m3(),
                v.total_residual(),
                seeded.land_m2,
            );
        }
        install_founders_with(&mut fauna, &policies).expect("the explicit founder policies validate");
        introduce_into(&world, &flora, &mut fauna);
        let mut sim = Sim::ambient(world, flora, fauna, SimConfig::experiment());
        run(&mut sim, hours, 0, save.as_ref(), &timing, stage, &SummaryStart::default());
        return;
    }
    let params = resolve(cfg.sim.world.clone());
    let mut world = if generated {
        // The closed budget's water is the retired flora study's: the shower rate it ran on,
        // the aquifer charged a metre above the basin floor, and the outlet open — which
        // in a closed world is the return flow into the atmosphere, not an export.
        let mut world_cfg = params.world.clone();
        if closed {
            let dry = VoxelConfig::default().sim.world;
            let basin_floor_m = World::new(dry.clone())
                .outlet_cell()
                .map_or(0.0, |(_, y, _)| f64::from(y))
                * dry.voxel_m;
            world_cfg = cubarium_voxel::Config {
                rain_m_per_s: HARNESS_RAIN_M_PER_S,
                evaporation_m_per_s: CLOSED_EVAPORATION_M_PER_S,
                initial_aquifer_head_m: basin_floor_m + 1.0,
                closed_water_budget: true,
                ..world_cfg
            };
        }
        let mut w = World::new(world_cfg);
        if closed {
            w.apply(WorldCommand::SetOutlet { open: true });
        }
        w
    } else {
        assert!(
            !closed,
            "the closed budget is measured on the generated world"
        );
        scene::authored(params.world.clone())
    };
    eprintln!(
        "scene: {} world, {} water budget",
        if generated { "generated" } else { "authored" },
        if closed { "closed" } else { "open" }
    );

    let mut flora = Flora::new(params.flora.clone());
    let mut fauna = Fauna::new(params.fauna.clone());
    let seeded = habitat::seed(&mut world, &mut flora, &mut fauna);
    eprintln!(
        "seeded: stands={} logs={} litter_tiles={} founders={:?} animals={}",
        seeded.stands,
        seeded.logs,
        seeded.litter_tiles,
        seeded.founders,
        seeded.animals()
    );
    install_founders_with(&mut fauna, &policies).expect("the explicit founder policies validate");
    introduce_into(&world, &flora, &mut fauna);

    // The live founders sense a settled litter field; the ambient run settles it the
    // same way before the first tick.
    let mut senses = Senses::with_cue(fauna.config().cue);
    senses.settle(&world.view(), &flora.view());
    let mut sim = Sim::new(world, flora, fauna, SimConfig::experiment(), Some(senses));

    run(&mut sim, hours, 0, save.as_ref(), &timing, stage, &SummaryStart::default());
}

/// How the tick is run and timed: `overlap=`, `ab=` and `modes=`.
#[derive(Clone)]
struct Timing {
    drift: Option<census_drift::Config>,
    vitals: Option<(String, VitalsOptions)>,
    policies: Vec<(Founder, std::path::PathBuf)>,
    /// `--weather-log FILE`: one row per finished rain event.
    weather_log: Option<String>,
    overlap: Option<bool>,
    ab_from_min: Option<u64>,
    nice_water: Option<i32>,
    /// The `ab=` rotation: `None` the chained tick, `Some(split)` the overlapped one
    /// (`Some(None)` at its default split).
    modes: Vec<Option<Option<(usize, usize)>>>,
    /// `meadow_patch_min_faces=N` (default [`MEADOW_PATCH_MIN_FACES`]): the size a patch
    /// must reach to count in the rows' `*_patches` columns.
    patch_min: usize,
    /// How this process's run began: the vitals readouts' segment rule.
    segment_kind: SegmentKind,
    /// `edit=FILE.toml`: a scenario file's edits (`cubarium_voxel_sim::edit::Scenario`),
    /// applied after founding or `load=`, before the first tick. Not carried into `resume=`.
    edit: Option<String>,
    /// `harvest=FILE.toml` [`harvest_out=FILE`]: the scripted harvester (`support/harvest.rs`,
    /// HARVEST-PROBE). Carried into `resume=`.
    harvest_args: Vec<String>,
    /// `colonists=FILE.toml` [`colonists_out=FILE`]: COLONIST-BODY's probe
    /// (`support/colonists.rs`): colonists placed near the lake at a minute and followed.
    colonist_args: Vec<String>,
    /// QUICK-CKPT: the grown-world cache this growing run saves into at its minute (before
    /// the colonists come), and whether the entry there was refused (replace it).
    grown_store: Option<(cubarium_voxel_sim::grown::Cache, Option<String>)>,
    /// QUICK-CKPT: this run starts on a grown world from the cache: the colonists' minute
    /// hooks run at the start minute, before its first row, as the grown run's do.
    grown_start: bool,
    /// QUICK-CKPT: a colony quick's (`colony_quick=` with `colonists=`) colonists arrive at the
    /// first dawn at or after the spec's `at_min`, and the run is lengthened by the wait so
    /// the colony window after arrival keeps its length.
    arrive_at_dawn: bool,
}

/// How a process's run began, for the vitals readouts (doc comment, `vitals=`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum SegmentKind {
    Found,
    Load,
    Resume,
}

/// Step the coupled layers for the asked-for hours, writing one row a simulated minute.
/// Both arms end here, so a preset world is measured by the same code path as the ridge.
/// A loaded run starts at `minute0` and prints from the minute after it.
/// `CUB_STEER_LOG=FILE` (a diagnostic, env only): per minute and lineage, the body-ticks
/// each write-side layer held ([`cubarium_voxel_fauna::Steer`]) and the population, as
/// `minute,lineage,what,count` rows — the heuristic-behaviour comparison of two builds.
/// `CUB_TAP=1` runs the executed-action tap (contract v3, P0) the whole run, drained each
/// minute (`minute,all,tap_samples,N`), so a tapped and an untapped run can be compared.
struct SteerLog {
    out: std::io::BufWriter<std::fs::File>,
    counts: std::collections::BTreeMap<(usize, &'static str), u64>,
    tap: bool,
}

/// ROUTE-GRAPH's measurement: `CUB_TICK_LOG=FILE` writes one row a simulated minute — the
/// ticks' wall time (mean, max, how many over 100 ms), the ticks it rained, and the walking
/// graphs' cumulative cost (`Fauna::route_stats`; PATH-S5: with the route-field caches'
/// searches, fields kept and the searches the keys before would have run).
struct TickLog {
    out: std::io::BufWriter<std::fs::File>,
    ms: Vec<f64>,
    raining: u64,
}

impl TickLog {
    fn from_env() -> Option<TickLog> {
        use std::io::Write as _;
        let path = std::env::var("CUB_TICK_LOG").ok()?;
        let mut out = std::io::BufWriter::new(std::fs::File::create(&path).expect("the tick log"));
        // PATH-S5: per route-field cache (hunt, pack, den, pup), the searches run, the
        // fields served unchanged on a later graph (`kept`) and the searches the keys before
        // PATH-S5 would have run; cumulative like the rest.
        let fields = ["hunt", "pack", "den", "pup"].map(|c| format!("{c}_builds,{c}_build_s,{c}_kept,{c}_renumbered,{c}_old_builds,{c}_checked")).join(",");
        writeln!(out, "minute,ticks,ms_mean,ms_max,ticks_over_100ms,raining_ticks,terrain_builds,terrain_s,terrain_max_s,checks,check_s,derives,derive_s,water_reads,{fields}")
            .expect("the tick log");
        Some(TickLog { out, ms: Vec::new(), raining: 0 })
    }

    fn tick(&mut self, ms: f64, sim: &Sim) {
        self.ms.push(ms);
        self.raining += u64::from(sim.world().view().is_raining());
    }

    fn minute(&mut self, minute: u64, sim: &Sim) {
        use std::io::Write as _;
        let n = self.ms.len().max(1) as f64;
        let mean = self.ms.iter().sum::<f64>() / n;
        let max = self.ms.iter().copied().fold(0.0, f64::max);
        let over = self.ms.iter().filter(|&&m| m > 100.0).count();
        let r = sim.fauna().route_stats();
        let fields = [r.hunt_fields, r.pack_fields, r.den_fields, r.pup_fields]
            .map(|f| format!("{},{:.4},{},{},{},{}", f.builds, f.build_s, f.kept, f.renumbered, f.old_builds, f.checked))
            .join(",");
        let _ = writeln!(
            self.out,
            "{minute},{},{mean:.3},{max:.3},{over},{},{},{:.4},{:.4},{},{:.4},{},{:.4},{},{fields}",
            self.ms.len(),
            self.raining,
            r.terrain_builds,
            r.terrain_s,
            r.terrain_max_s,
            r.checks,
            r.check_s,
            r.derives,
            r.derive_s,
            r.water_reads
        );
        let _ = self.out.flush();
        self.ms.clear();
        self.raining = 0;
    }
}

impl SteerLog {
    fn from_env(sim: &mut Sim) -> Option<SteerLog> {
        let path = std::env::var("CUB_STEER_LOG").ok()?;
        let tap = std::env::var("CUB_TAP").is_ok_and(|v| v == "1");
        if tap {
            sim.fauna_mut().start_tap();
        }
        let out = std::io::BufWriter::new(std::fs::File::create(&path).expect("the steer log"));
        Some(SteerLog { out, counts: Default::default(), tap })
    }

    fn tick(&mut self, sim: &mut Sim, tick: u64) {
        use std::io::Write as _;
        let fauna = sim.fauna();
        for a in fauna.view().animals {
            let Some(f) = a.founder else { continue };
            let s = fauna.steer_of(a.id).map_or("none", |s| s.name());
            *self.counts.entry((f.index(), s)).or_default() += 1;
        }
        if tick % TICKS_PER_MIN != 0 {
            return;
        }
        let minute = tick / TICKS_PER_MIN;
        for ((k, s), n) in std::mem::take(&mut self.counts) {
            let _ = writeln!(self.out, "{minute},{},{s},{n}", Founder::ALL[k].name());
        }
        let mut pop = [0u64; Founder::COUNT];
        for a in fauna.view().animals {
            if let Some(f) = a.founder {
                pop[f.index()] += 1;
            }
        }
        for f in Founder::ALL {
            let _ = writeln!(self.out, "{minute},{},pop,{}", f.name(), pop[f.index()]);
        }
        if self.tap {
            let n: usize = sim.fauna_mut().take_tap().map_or(0, |t| t.streams().map(|(_, _, s)| s.len()).sum());
            sim.fauna_mut().start_tap();
            let _ = writeln!(self.out, "{minute},all,tap_samples,{n}");
        }
        let _ = self.out.flush();
    }
}

/// Saved ledger history to exclude from stderr summaries. CSV rows deliberately retain
/// their lifetime counters so a continuation can still be joined to its founding run.
#[derive(Default)]
struct SummaryStart {
    fauna: cubarium_voxel_fauna::FaunaLedger,
    flora: cubarium_voxel_flora::FloraLedger,
    loaded: bool,
}

impl SummaryStart {
    /// Only the ledger fields used by the summaries below are read from this result.
    fn fauna(
        &self,
        total: &cubarium_voxel_fauna::FaunaLedger,
    ) -> cubarium_voxel_fauna::FaunaLedger {
        let mut delta = *total;
        if self.loaded {
            macro_rules! counts {
                ($($field:ident),+ $(,)?) => { $(
                    delta.$field = std::array::from_fn(|i| total.$field[i] - self.fauna.$field[i]);
                )+ };
            }
            counts!(
                alive_ticks_by_founder,
                alive_day_ticks_by_founder,
                awake_ticks_by_founder,
                awake_day_ticks_by_founder,
                rest_bouts_by_founder,
                alarm_wakes_by_founder,
                paced_ticks_by_founder,
                paused_ticks_by_founder,
                swallowed_by_founder,
                fruit_eaten_by_source,
                fruit_bites_by_source,
                contact_visits_by_founder,
                sips_by_kind,
                clutches_by_founder,
                vine_clutches_by_founder,
                eggs_laid_by_founder,
                eggs_hatched_by_founder,
                eggs_lost_by_founder,
                nest_holds_by_founder,
                nest_searches_by_founder,
                nest_refusals_by_founder,
            );
            delta.eaten_by_founder_food = std::array::from_fn(|f| {
                std::array::from_fn(|i| {
                    total.eaten_by_founder_food[f][i] - self.fauna.eaten_by_founder_food[f][i]
                })
            });
        }
        delta
    }

    fn flora(
        &self,
        total: &cubarium_voxel_flora::FloraLedger,
    ) -> cubarium_voxel_flora::FloraLedger {
        let mut delta = total.clone();
        if self.loaded {
            macro_rules! counts {
                ($($field:ident),+ $(,)?) => { $(
                    delta.$field = std::array::from_fn(|i| total.$field[i] - self.flora.$field[i]);
                )+ };
            }
            counts!(
                flower_visits,
                seeds_germinated,
                clonal_births,
                seeds_landed,
                seeds_died,
                seeds_lost,
                overtopped
            );
            delta.establishments -= self.flora.establishments;
        }
        delta
    }
}

fn run(
    sim: &mut Sim,
    hours: f64,
    minute0: u64,
    save: Option<&SaveAt>,
    timing: &Timing,
    stage: Option<(staged::StageConfig, Vec<String>)>,
    summary_start: &SummaryStart,
) {
    if summary_start.loaded {
        eprintln!("summary_scope: ledger_counters=since_load csv_counters=total");
    }
    let start_tick = minute0 * TICKS_PER_MIN;
    let mut drift = timing.drift.clone().map(census_drift::Recorder::new);
    if let Some(d) = &mut drift {
        d.validate(start_tick, start_tick + (hours * 3600.0 * f64::from(TICK_HZ)) as u64).unwrap_or_else(|e| panic!("{e}"));
        d.poll(sim, start_tick);
    }
    // `edit=FILE.toml`: the scenario's edits, before anything reads the world.
    if let Some(path) = &timing.edit {
        let scenario = cubarium_voxel_sim::edit::Scenario::read(std::path::Path::new(path)).unwrap_or_else(|e| panic!("{e}"));
        let report = sim.edit(|e| scenario.apply(e));
        for line in &report.applied {
            eprintln!("edit applied: {line}");
        }
        for line in &report.refused {
            eprintln!("edit refused: {line}");
        }
        eprintln!("edit: {} applied, {} refused, from {path}", report.applied.len(), report.refused.len());
    }
    if let Some(d) = &mut drift { d.after_edits(sim); }
    for lineage in Founder::ALL {
        let fauna = sim.fauna();
        let source = if fauna.policy_driven(lineage) {
            timing.policies.iter().find(|(f, _)| *f == lineage).map_or_else(
                || "explicit policy".into(),
                |(_, path)| format!("file {}", path.display()))
        } else { "heuristic".into() };
        eprintln!("installed_driver lineage={} source={source} weights={:016x}",
            lineage.name(), fauna.policy_digest(lineage));
    }
    if let Some(on) = timing.overlap {
        sim.set_overlap(on);
    }
    // `nice_water=N`: the water pools' workers at nice N (measurement). `Sim::new`
    // built the pools.
    if let Some(n) = timing.nice_water {
        cubarium::voxel::chiplet::nice_water_pools(n);
    }
    // Include minute-zero colony events in the staged liveness baseline.
    let mut colony_run = colony_manager::Driver::from_args(&timing.colonist_args, sim, minute0, timing.segment_kind != SegmentKind::Found);
    let mut total_ticks = (hours * 3600.0 * f64::from(TICK_HZ)) as u64;
    // QUICK-CKPT: a quick's colonists arrive at the first dawn at or after `at_min`; the run
    // waits for it and keeps its window after arrival (a resumed one keeps its own end).
    let dawn = if timing.arrive_at_dawn {
        timing
            .colonist_args
            .iter()
            .find_map(|a| a.strip_prefix("colonists="))
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| t.parse::<toml::Table>().ok())
            .and_then(|t| t.get("at_min").and_then(toml::Value::as_integer))
            .map(|at| {
                let at = at as u64;
                let dawn = cubarium_voxel_sim::grown::first_dawn_min(sim.world(), minute0, at);
                eprintln!("arrival: the first dawn at or after minute {at} is minute {dawn} (+{} min)", dawn - at);
                total_ticks += (dawn - at) * TICKS_PER_MIN;
                dawn
            })
    } else {
        None
    };
    // A staged run (`run=DIR`): checkpoints, `STOP`, the liveness check; a resumed one
    // keeps its own end.
    let mut runner = stage.map(|(cfg, args)| {
        let end = minute0 + total_ticks / TICKS_PER_MIN;
        staged::Runner::start(cfg, &args, sim, minute0, end).unwrap_or_else(|e| {
            eprintln!("staged: the load check failed — {e}");
            std::process::exit(2)
        })
    });
    if let Some(r) = &runner {
        total_ticks = (r.end_minute() - minute0) * TICKS_PER_MIN;
        eprintln!("staged run {} to minute {}", r.dir().display(), r.end_minute());
    }
    let save_min = save.map(|s| s.minute.unwrap_or(minute0 + total_ticks / TICKS_PER_MIN));
    eprintln!("census: actual world seed {}", sim.world().config().seed);
    // The reachability readout at founding (training maps): per lineage, how its walkable
    // land splits under its own route map; `reach.tsv` beside the vitals when asked.
    // LS-CALM (2026-10-16): also at a loaded run's start and at every run's end
    // (`reach-m<minute>.tsv`), so a run can tell whether bodies ended on new ground (out of
    // their lineage's largest walkable component).
    {
        let reach = habitat::reachability(sim.world(), sim.flora(), sim.fauna());
        let file = if minute0 == 0 { "reach.tsv".to_string() } else { format!("reach-m{minute0}.tsv") };
        reach_report(&reach, "reach", timing.vitals.as_ref().map(|(d, _)| d.as_str()), &file);
    }
    print_header(sim.fauna().config());
    let mut harvester = harvest::Harvester::from_args(&timing.harvest_args, minute0, timing.segment_kind == SegmentKind::Resume);
    if let Some(h) = harvester.as_mut()
        && timing.segment_kind != SegmentKind::Resume
    {
        h.start(sim, minute0);
    }
    let mut colonists = colonists::Colonists::from_args(&timing.colonist_args, minute0, timing.segment_kind == SegmentKind::Resume);
    if let (Some(c), Some(dawn)) = (colonists.as_mut(), dawn) {
        c.arrive_at(dawn);
    }
    // J-GATHER's quick (`colony_quick=gather`).
    let mut gather_quick = gather_quick::Quick::from_args(&timing.colonist_args);
    // J-WOOD-MEAT's quick (`colony_quick=wood_meat`).
    let mut wood_meat_quick = wood_meat_quick::Quick::from_args(&timing.colonist_args);
    if timing.grown_start {
        // QUICK-CKPT: a grown world from the cache. The grown run places the colonists in its
        // minute hook at `at_min`, before that minute's row; this run's start minute is that
        // minute, so the same hooks run here, before its first row.
        if let Some(c) = colonists.as_mut() {
            c.minute(sim, minute0);
        }
        if let Some(q) = gather_quick.as_mut() {
            q.minute(sim, minute0);
        }
        if let Some(q) = wood_meat_quick.as_mut() {
            q.minute(sim, minute0);
        }
    } else if let Some(c) = colonists.as_mut() {
        c.adopt(sim, minute0);
    }
    // The world's shape and topology (WRAP-CORE), founded or loaded: a save made before the
    // field existed says `Ring`.
    {
        let c = sim.layers().0.config();
        eprintln!("world: {}x{}x{} at {} m, topology {:?}", c.width, c.height, c.depth, c.voxel_m, c.topology);
    }
    // Every run's first row is its start: a founding's minute 0, or the load minute of a
    // loaded or resumed one, before any tick.
    let mut lj = LjChain::new(sim);
    let laying = sim.fauna_mut().sample_larva_laying();
    print_row(minute0, sim, 0.0, timing.patch_min, &colony_run, &lj, laying);
    let mut herd = HerdLog::default();
    herd.minute(sim);
    let mut tick = minute0 * TICKS_PER_MIN;
    let total_ticks = tick + total_ticks;
    if let Some(d) = &drift { d.validate(tick, total_ticks).unwrap_or_else(|e| panic!("{e}")); }
    let mut window = SeedWindow::default();
    let mut phases = PhaseWindow::default();
    let mut since = std::time::Instant::now();
    let mut weather = WeatherLog::new(sim, timing.weather_log.as_deref());
    let mut deaths = DeathLog::new(sim);
    let mut spells = SpellLog::new(sim);
    let mut vine = VineLog::new();
    let mut vitals = timing.vitals.as_ref().map(|(dir, options)| {
        VitalsLog::new(dir, *options, sim, minute0, total_ticks / TICKS_PER_MIN, timing.segment_kind)
            .unwrap_or_else(|e| panic!("vitals readouts in {dir}: {e}"))
    });
    let mut pup_feeds = timing.vitals.as_ref().map(|(dir, _)| PupFeeds::new(dir, sim));
    let mut vitals_time = std::time::Duration::ZERO;
    let first_tick = tick;
    let mut steer_log = SteerLog::from_env(sim);
    let mut shredder_probe = sp_shredder_probe::Probe::new(sim);
    let mut tick_log = TickLog::from_env();
    // PATH-S5's check: `CUB_ROUTE_FIELD_CHECK=1` recomputes every route field the caches serve
    // and panics on a difference (`Fauna::set_route_field_check`).
    if std::env::var("CUB_ROUTE_FIELD_CHECK").is_ok_and(|v| v == "1") {
        sim.fauna_mut().set_route_field_check(true);
    }
    // TEMPERAMENT: each living lineage's dials (count, then mean and sd per trait) at the run's
    // start, every world-hour and at its end. A dev log only.
    temperament_lines(sim, "start");
    while tick < total_ticks {
        lj.before(sim);
        let hatched_before = sim.fauna().view().ledger.eggs_hatched_by_founder[Founder::Lanternjaw.index()];
        // Vitals need exact kill masses, including after a drift window closes.
        if vitals.is_some() && sim.fauna().census_readout().is_none() {
            sim.fauna_mut().set_census_readout(true);
        }
        let stepped = std::time::Instant::now();
        if let Some(p) = pup_feeds.as_mut() { p.before(sim); }
        sim.step();
        if let Some(p) = pup_feeds.as_mut() { p.after(sim, tick + 1); }
        if let Some(t) = tick_log.as_mut() {
            t.tick(stepped.elapsed().as_secs_f64() * 1e3, sim);
        }
        lj.after(sim, hatched_before);
        if let Some(c) = colonists.as_mut() {
            c.tick(sim);
        }
        colony_run.tick(sim);
        if let Some(q) = gather_quick.as_mut() {
            q.tick(sim);
        }
        if let Some(q) = wood_meat_quick.as_mut() {
            q.tick(sim);
        }
        tick += 1;
        if tick % u64::from(TICK_HZ) == 0 {
            if let Some(p) = shredder_probe.as_mut() { p.sample(sim); }
        }
        if let Some(l) = steer_log.as_mut() {
            l.tick(sim, tick);
        }
        if let Some(v) = vitals.as_mut() {
            let start = std::time::Instant::now();
            v.recorder.observe(sim.fauna(), tick);
            if tick % u64::from(TICK_HZ) == 0 || tick == total_ticks {
                v.recorder.sample(sim.fauna(), tick as f64 / f64::from(TICK_HZ));
            }
            vitals_time += start.elapsed();
        }
        if let Some(d) = &mut drift { d.poll(sim, tick); }
        weather.poll(sim);
        deaths.poll(sim, tick);
        vine.poll(sim, tick, summary_start);
        if let Some(r) = runner.as_mut() {
            r.tick(sim);
        }
        if tick % TICKS_PER_MIN == 0 {
            let ms = since.elapsed().as_secs_f64() * 1e3 / TICKS_PER_MIN as f64;
            let minute = tick / TICKS_PER_MIN;
            if let Some(v) = vitals.as_mut() {
                let start = std::time::Instant::now();
                v.minute(sim, minute as f64).expect("write vitals minute");
                vitals_time += start.elapsed();
            }
            // QUICK-CKPT: the grown world into the cache at its minute, before the colonists.
            if let Some((cache, refused)) = &timing.grown_store
                && minute == cache.minute()
            {
                let (w, fl, fa) = sim.layers();
                match cache.store(w, fl, fa, refused.is_some()) {
                    Ok(path) => match refused {
                        None => eprintln!("grown world: grew and saved {}", path.display()),
                        Some(why) => eprintln!("grown world: refused ({why}), regrew; saved {}", path.display()),
                    },
                    Err(e) => eprintln!("grown world: could not save it ({e}); the run goes on"),
                }
            }
            // HARVEST-PROBE: this minute's takes, before its row reads the world.
            if let Some(h) = harvester.as_mut() {
                h.minute(sim, minute);
            }
            // COLONIST-BODY: the placement at its minute, then each colonist's row.
            if let Some(c) = colonists.as_mut() {
                c.minute(sim, minute);
            }
            colony_run.minute(sim, minute);
            if let Some(q) = gather_quick.as_mut() {
                q.minute(sim, minute);
            }
            if let Some(q) = wood_meat_quick.as_mut() {
                q.minute(sim, minute);
            }
            let laying = sim.fauna_mut().sample_larva_laying();
            print_row(minute, sim, ms, timing.patch_min, &colony_run, &lj, laying);
            if minute % 60 == 0 {
                temperament_lines(sim, &format!("minute={minute}"));
            }
            if let Some(t) = tick_log.as_mut() {
                t.minute(minute, sim);
            }
            herd.minute(sim);
            spells.minute(sim, minute);
            phases.report(minute, sim, ms);
            if let Some(from) = timing.ab_from_min.filter(|from| minute >= *from) {
                let n = timing.modes.len() as u64;
                match timing.modes[((minute - from + 1) % n) as usize] {
                    None => sim.set_overlap(false),
                    Some(split) => {
                        cubarium_voxel_sim::set_overlap_split(split);
                        sim.set_overlap(true);
                    }
                }
            }
            if let Some(s) = save {
                s.at_minute(sim, tick / TICKS_PER_MIN, save_min);
            }
            since = std::time::Instant::now();
            if let Some(r) = runner.as_mut()
                && let Some(ended) = r.minute(sim, tick / TICKS_PER_MIN)
            {
                eprintln!("staged: {ended:?} at minute {}", tick / TICKS_PER_MIN);
                if ended != staged::Ended::Done {
                    window.report(tick, sim, summary_start);
                    break;
                }
            }
        }
        if tick % (60 * TICKS_PER_MIN) == 0 || tick == total_ticks {
            window.report(tick, sim, summary_start);
        }
    }
    if let Some(v) = vitals.as_mut() {
        let start = std::time::Instant::now();
        if tick % TICKS_PER_MIN != 0 {
            v.minute(sim, tick as f64 / TICKS_PER_MIN as f64).expect("write final vitals");
        }
        v.finish(tick as f64 / TICKS_PER_MIN as f64).expect("finish life table");
        vitals_time += start.elapsed();
        eprintln!("vitals: readout_ms_per_tick={:.6} ticks={}",
            vitals_time.as_secs_f64() * 1e3 / (tick - first_tick).max(1) as f64,
            tick - first_tick);
    }
    if let Some(d) = &mut drift { d.finish(sim, tick).unwrap_or_else(|e| panic!("{e}")); }
    {
        let reach = habitat::reachability(sim.world(), sim.flora(), sim.fauna());
        let minute = tick / TICKS_PER_MIN;
        reach_report(&reach, "reach end", timing.vitals.as_ref().map(|(d, _)| d.as_str()), &format!("reach-m{minute}.tsv"));
    }
    weather.summary(sim);
    if let Some(c) = colonists.as_mut() {
        c.finish(sim, tick / TICKS_PER_MIN);
    }
    colony_run.finish(sim);
    if let Some(q) = gather_quick.as_mut() {
        q.finish(sim);
    }
    if let Some(q) = wood_meat_quick.as_mut() {
        q.finish(sim);
    }
    if let Some(p) = shredder_probe { p.report(sim); }
    spells.end(tick / TICKS_PER_MIN);
    lj.summary(sim);
    vine.summary(sim, summary_start);
    forage_summary(sim);
    herd.summary(sim);
    rhythm_summary(sim, summary_start);
    temperament_lines(sim, "end");
    let ledger = summary_start.fauna(sim.fauna().view().ledger);
    let shredder_intake: f64 = ledger.eaten_by_founder_food[Founder::Blind.index()].iter().sum();
    eprintln!("decay probe: shredder_intake_organic={shredder_intake:.6}");
    // ROLES5: the egg-laying refusals, last in err.log.
    eprintln!(
        "{}",
        lay_refusal_line(sim.fauna().lay_refusals_by_founder(), &ledger.nest_refusals_by_founder, &sim.fauna().nest_seek_tally())
    );
}

/// TEMPERAMENT's readout (never scored, never on the display): one `temperament:` line per
/// living lineage at `at` ([`cubarium_voxel_fauna::temperament::lines`]).
fn temperament_lines(sim: &Sim, at: &str) {
    for line in cubarium_voxel_fauna::temperament::lines(sim.fauna().view().animals, at) {
        eprintln!("{line}");
    }
}

/// ROLES5's readout of why egg-layers did not lay (never scored), one line: per lineage
/// held at any gate since load, the body-seconds a breeding-size body was held at each of
/// `lay`'s gates ([`cubarium_voxel_fauna::LAY_GATES`]: surplus hold, interval, clutch wait,
/// wall, egg site, crowded nest with its retry wait, on a walk off a crowded nest) and the
/// crowded-nest refusals, events; then SHREDDER-NEST's walks off a crowded nest since load
/// (`walk_offs` begun, `walk_lays` ended by a clutch, `give_ups`).
fn lay_refusal_line(
    held: &[[u64; cubarium_voxel_fauna::LAY_GATES.len()]; Founder::COUNT],
    refusals: &[u64; Founder::COUNT],
    seek: &[cubarium_voxel_fauna::NestSeekTally; Founder::COUNT],
) -> String {
    let mut parts = Vec::new();
    for f in Founder::ALL {
        let k = f.index();
        let t = seek[k];
        if held[k].iter().all(|&t| t == 0) && refusals[k] == 0 && t == cubarium_voxel_fauna::NestSeekTally::default() {
            continue;
        }
        let gates: Vec<String> = cubarium_voxel_fauna::LAY_GATES
            .iter()
            .zip(held[k])
            .map(|(name, ticks)| format!("{name}={:.0}", ticks as f64 / f64::from(TICK_HZ)))
            .collect();
        parts.push(format!(
            "{} {} refused={} walk_offs={} walk_lays={} give_ups={}",
            f.name(),
            gates.join(" "),
            refusals[k],
            t.walk_offs,
            t.walk_lays,
            t.give_ups
        ));
    }
    if parts.is_empty() {
        parts.push("none".to_string());
    }
    format!("lay refusals (body-s held by gate since load; refused = crowded-nest events): {}", parts.join("; "))
}

/// RHYTHMS-CADENCE's readout over the run (the ledger's counters; never scored): one
/// `rhythm:` line per lineage that lived — its awake share with the sun up and down, rest
/// bouts begun, sleepers woken by an alarm, the organic it swallowed, and the paced seconds
/// of its heuristic walking with their paused share.
fn rhythm_summary(sim: &Sim, start: &SummaryStart) {
    for line in rhythm_lines(&start.fauna(sim.fauna().view().ledger)) {
        eprintln!("{line}");
    }
}

fn rhythm_lines(l: &cubarium_voxel_fauna::FaunaLedger) -> Vec<String> {
    let mut lines = Vec::new();
    for f in cubarium_voxel_fauna::Founder::ALL {
        let k = f.index();
        if l.alive_ticks_by_founder[k] == 0 {
            continue;
        }
        let share = |a: u64, b: u64| {
            if b > 0 {
                format!("{:.3}", a as f64 / b as f64)
            } else {
                "-".to_string()
            }
        };
        let night_alive = l.alive_ticks_by_founder[k] - l.alive_day_ticks_by_founder[k];
        let night_awake = l.awake_ticks_by_founder[k] - l.awake_day_ticks_by_founder[k];
        lines.push(format!(
            "rhythm: {} awake_day={} awake_night={} rest_bouts={} alarm_wakes={} swallowed={:.5} paced_s={:.0} pause_share={}",
            f.name(),
            share(l.awake_day_ticks_by_founder[k], l.alive_day_ticks_by_founder[k]),
            share(night_awake, night_alive),
            l.rest_bouts_by_founder[k],
            l.alarm_wakes_by_founder[k],
            l.swallowed_by_founder[k],
            l.paced_ticks_by_founder[k] as f64 / f64::from(TICK_HZ),
            share(l.paused_ticks_by_founder[k], l.paced_ticks_by_founder[k]),
        ));
    }
    lines
}

/// HERD-PULL's diagnostics over the run (never scored): per lineage, the mean distance from
/// each body to its nearest other body of its lineage (`Fauna::mean_nearest_kin_m`) at the
/// first and last minute rows and averaged over them; the share of its herd response's
/// cropping samples spent in a scan pause; and the controller samples the drift back leaned.
/// One `herd:` line per lineage with two bodies at some minute row, or that scanned.
#[derive(Default)]
struct HerdLog {
    first: [Option<f64>; cubarium_voxel_fauna::Founder::COUNT],
    last: [Option<f64>; cubarium_voxel_fauna::Founder::COUNT],
    sum: [f64; cubarium_voxel_fauna::Founder::COUNT],
    rows: [u32; cubarium_voxel_fauna::Founder::COUNT],
}

impl HerdLog {
    fn minute(&mut self, sim: &Sim) {
        for f in cubarium_voxel_fauna::Founder::ALL {
            let d = sim.fauna().mean_nearest_kin_m(f, sim.world().config().wrap_m());
            let k = f.index();
            if self.rows[k] == 0 && self.first[k].is_none() {
                self.first[k] = d;
            }
            self.last[k] = d;
            if let Some(d) = d {
                self.sum[k] += d;
                self.rows[k] += 1;
            }
        }
    }

    fn summary(&self, sim: &Sim) {
        let tally = sim.fauna().herd_tally();
        let fmt = |d: Option<f64>| d.map_or("-".to_string(), |d| format!("{d:.2}"));
        for f in cubarium_voxel_fauna::Founder::ALL {
            let k = f.index();
            let t = tally[k];
            if self.rows[k] == 0 && t.crop_samples == 0 {
                continue;
            }
            eprintln!(
                "herd: {} nearest_kin_m first={} last={} mean={} rows={} scan_share={:.4} crop_samples={} pulled_samples={}",
                f.name(),
                fmt(self.first[k]),
                fmt(self.last[k]),
                fmt((self.rows[k] > 0).then(|| self.sum[k] / f64::from(self.rows[k]))),
                self.rows[k],
                t.scan_samples as f64 / t.crop_samples.max(1) as f64,
                t.crop_samples,
                t.pulled_samples,
            );
        }
    }
}

/// FORAGE-LEAVE's readout over the run (it is session state, so a segment's own): one
/// `forage:` line per lineage whose heuristic held still to feed — stays ended, seconds
/// spent in stays, the longest ended stay, the stays still under way and the longest of
/// them, the mean interval offer (a fraction of the rate that fills its stomach), the
/// share of offers under `give_up_fraction`, patches given up and samples walked off one.
fn forage_summary(sim: &Sim) {
    let fauna = sim.fauna();
    let tally = fauna.forage_tally();
    let open = fauna.forage_stays();
    let animals = fauna.view().animals;
    for f in cubarium_voxel_fauna::Founder::ALL {
        let t = tally[f.index()];
        let mine: Vec<f64> = open
            .iter()
            .filter(|(id, _, _)| animals.iter().any(|a| a.id == *id && a.founder == Some(f)))
            .map(|o| o.1)
            .collect();
        if t.stay_samples == 0 && mine.is_empty() {
            continue;
        }
        let samples = t.offer_samples.max(1) as f64;
        eprintln!(
            "forage: {} stays={} stay_s={:.0} max_ended_s={:.0} open={} max_open_s={:.0} \
             mean_offer={:.3} low_offer_share={:.3} give_ups={} leave_samples={}",
            f.name(),
            t.stays,
            t.stay_s,
            t.stay_max_s,
            mine.len(),
            mine.iter().copied().fold(0.0, f64::max),
            t.offer_sum / samples,
            t.offer_low as f64 / samples,
            t.give_ups,
            t.leave_samples,
        );
    }
}

/// Streaming deaths and minute snapshots; living life-table rows appear at run end.
/// The segment rule is in the doc comment (`vitals=`).
struct VitalsLog {
    recorder: VitalsRecorder,
    animals: std::io::BufWriter<std::fs::File>,
    plants: std::io::BufWriter<std::fs::File>,
    lives: std::io::BufWriter<std::fs::File>,
    meta_path: std::path::PathBuf,
    meta: serde_json::Value,
}

impl VitalsLog {
    fn new(
        dir: &str,
        options: VitalsOptions,
        sim: &Sim,
        minute0: u64,
        end_minute: u64,
        kind: SegmentKind,
    ) -> Result<Self, String> {
        let dir = std::path::Path::new(dir);
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let meta_path = dir.join("meta.json");
        let minute = minute0 as f64;
        // A resume continues the files; a founding or a load starts them fresh.
        let previous: Option<serde_json::Value> = (kind == SegmentKind::Resume)
            .then(|| std::fs::read_to_string(&meta_path).ok())
            .flatten()
            .and_then(|t| serde_json::from_str(&t).ok());
        let segment = match kind {
            SegmentKind::Found => 0,
            SegmentKind::Load => 1,
            SegmentKind::Resume => previous
                .as_ref()
                .and_then(|m| m["segment"].as_u64())
                .map_or(1, |s| s as u32 + 1),
        };
        let mut boundary_written = false;
        let open = |name: &str, header: &str, readout: vitals::Readout, boundary: &mut bool| {
            let path = dir.join(name);
            let existing = match kind {
                SegmentKind::Resume => std::fs::read_to_string(&path).ok(),
                _ => None,
            };
            let text = match existing {
                Some(text) => {
                    let (kept, at) = vitals::keep_through(&text, header, readout, minute)
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    *boundary |= at;
                    kept
                }
                None => format!("{header}\n"),
            };
            std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
            std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .map(std::io::BufWriter::new)
                .map_err(|e| format!("{}: {e}", path.display()))
        };
        let mut at_animals = false;
        let animals = open("vitals.csv", vitals::VITALS_HEADER, vitals::Readout::Minutes, &mut at_animals)?;
        let mut at_plants = false;
        let plants = open("plants_vitals.csv", vitals::PLANTS_HEADER, vitals::Readout::Minutes, &mut at_plants)?;
        let mut unused = false;
        let lives = open("life.csv", &vitals::life_header(), vitals::Readout::Life, &mut unused)?;
        let _ = at_plants;
        boundary_written |= at_animals;
        let config = sim.world().config();
        let ring_m = f64::from(config.width) * config.voxel_m;
        let mut segments: Vec<serde_json::Value> = previous
            .as_ref()
            .and_then(|m| m["segments"].as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s["minute_start"].as_f64().is_some_and(|m| m < minute))
            .collect();
        segments.push(serde_json::json!({
            "segment": segment,
            "kind": format!("{kind:?}").to_lowercase(),
            "minute_start": minute,
            "minute_end": end_minute as f64,
            "git_commit": cubarium::state::git_hash(),
        }));
        let meta = serde_json::json!({
            "voxel_m": config.voxel_m,
            "width": config.width,
            "depth": config.depth,
            "height": config.height,
            "ring_m": ring_m,
            "seed": config.seed,
            "segment": segment,
            "minute_start": minute,
            "minute_end": end_minute as f64,
            "git_commit": cubarium::state::git_hash(),
            "segments": segments,
            "starving_fullness": options.starving_fullness,
        });
        let mut recorder = VitalsRecorder::new(options, ring_m, segment, sim.fauna(), minute);
        recorder.set_voxel_m(sim.world().config().voxel_m);
        // `stuck_dump=FILE` (debug): every body the stuck rule exposes, per minute.
        if let Some(path) = std::env::args().find_map(|a| a.strip_prefix("stuck_dump=").map(str::to_string)) {
            let file = std::fs::File::create(&path).map_err(|e| format!("{path}: {e}"))?;
            recorder
                .set_stuck_dump(Box::new(std::io::LineWriter::new(file)))
                .map_err(|e| format!("{path}: {e}"))?;
        }
        let mut log = Self {
            recorder,
            animals,
            plants,
            lives,
            meta_path,
            meta,
        };
        log.write_meta().map_err(|e| e.to_string())?;
        // The load boundary's row, unless the resumed files already end with it.
        if boundary_written {
            let _ = log.recorder.minute(sim.flora(), sim.fauna(), minute);
        } else {
            log.minute(sim, minute).map_err(|e| e.to_string())?;
        }
        Ok(log)
    }

    fn write_meta(&self) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(&self.meta).map_err(std::io::Error::other)?;
        std::fs::write(&self.meta_path, text + "\n")
    }

    fn minute(&mut self, sim: &Sim, minute: f64) -> std::io::Result<()> {
        let (animals, plants) = self.recorder.minute(sim.flora(), sim.fauna(), minute);
        for r in animals { r.write_csv(&mut self.animals)?; }
        for r in plants { r.write_csv(&mut self.plants)?; }
        for r in self.recorder.take_dead() { r.write_csv(&mut self.lives)?; }
        self.animals.flush()?; self.plants.flush()?; self.lives.flush()
    }

    /// Living rows at the actual end minute, and the segment's end in `meta.json`.
    fn finish(&mut self, end_minute: f64) -> std::io::Result<()> {
        for r in self.recorder.take_dead() { r.write_csv(&mut self.lives)?; }
        for r in self.recorder.lives().filter(|r| r.died_minute.is_none()) { r.write_csv(&mut self.lives)?; }
        self.lives.flush()?;
        self.meta["minute_end"] = end_minute.into();
        if let Some(last) = self.meta["segments"].as_array_mut().and_then(|s| s.last_mut()) {
            last["minute_end"] = end_minute.into();
        }
        self.write_meta()
    }
}

/// `SPELLLOG=path` (env, package DORMANCY): **dry spells under the turf**. Each minute,
/// every springturf stand whose root box reads below the species' wake water
/// (`cure_resume_water`, through its moisture ramp: `μ < moisture_at(resume)`) is in a
/// spell; one line per spell when it ends: `site,start_min,end_min,len_min,how` with `how`
/// `wet` (the water came back), `died` (the stand is gone) or `run_end`, and whether the
/// stand was cured at its end. The ground's dry spells as the turf on it reads them.
struct SpellLog {
    out: Option<std::io::BufWriter<std::fs::File>>,
    open: std::collections::HashMap<u64, (cubarium_voxel_flora::Site, u64, bool)>,
    mu_wake: f64,
}

impl SpellLog {
    fn new(sim: &Sim) -> SpellLog {
        use std::io::Write;
        let out = std::env::var("SPELLLOG").ok().map(|p| {
            let mut f = std::io::BufWriter::new(std::fs::File::create(p).expect("spell log"));
            writeln!(f, "x,y,z,start_min,end_min,len_min,how,cured").unwrap();
            f
        });
        let sc = sim.flora().config().species(Plant::Springturf);
        SpellLog { out, open: std::collections::HashMap::new(), mu_wake: sc.moisture_at(sc.cure_resume_water) }
    }

    fn line(&mut self, site: cubarium_voxel_flora::Site, start: u64, end: u64, how: &str, cured: bool) {
        use std::io::Write;
        if let Some(f) = self.out.as_mut() {
            writeln!(f, "{},{},{},{start},{end},{},{how},{}", site.x, site.y, site.z, end - start, u8::from(cured)).unwrap();
        }
    }

    fn minute(&mut self, sim: &Sim, minute: u64) {
        if self.out.is_none() {
            return;
        }
        let f = sim.flora().view();
        let mut seen = std::collections::HashSet::with_capacity(self.open.len());
        let mut ended = Vec::new();
        for st in f.stands.iter().filter(|s| s.species == Plant::Springturf) {
            let dry = st.moisture < self.mu_wake;
            match (dry, self.open.get_mut(&st.id)) {
                (true, Some(e)) => {
                    e.2 = st.cured;
                    seen.insert(st.id);
                }
                (true, None) => {
                    self.open.insert(st.id, (st.site, minute, st.cured));
                    seen.insert(st.id);
                }
                (false, Some(_)) => ended.push((st.id, "wet", st.cured)),
                (false, None) => {}
            }
        }
        for (id, how, cured) in ended {
            if let Some((site, start, _)) = self.open.remove(&id) {
                self.line(site, start, minute, how, cured);
            }
        }
        let gone: Vec<u64> = self.open.keys().copied().filter(|id| !seen.contains(id)).collect();
        for id in gone {
            if let Some((site, start, cured)) = self.open.remove(&id) {
                self.line(site, start, minute, "died", cured);
            }
        }
        if minute % 30 == 0
            && let Some(f) = self.out.as_mut()
        {
            use std::io::Write;
            f.flush().ok();
        }
    }

    fn end(&mut self, minute: u64) {
        let open: Vec<_> = self.open.drain().collect();
        for (_, (site, start, cured)) in open {
            self.line(site, start, minute, "run_end", cured);
        }
        if let Some(f) = self.out.as_mut() {
            use std::io::Write;
            f.flush().ok();
        }
    }
}

/// `--weather-log`: the finished events, and the run's weather totals.
struct WeatherLog {
    out: Option<std::io::BufWriter<std::fs::File>>,
    seen: u64,
    start: cubarium_voxel::weather::WeatherCounts,
}

impl WeatherLog {
    fn new(sim: &Sim, path: Option<&str>) -> WeatherLog {
        use std::io::Write;
        let out = path.map(|p| {
            let mut f = std::io::BufWriter::new(
                std::fs::File::create(p).unwrap_or_else(|e| panic!("--weather-log {p}: {e}")),
            );
            writeln!(
                f,
                "start_tick,end_tick,mode,cause,rh,temp_c,day_phase,since_prev_s,volume_m3,moist"
            )
            .expect("the weather log");
            f
        });
        let counts = sim.world().weather().counts;
        WeatherLog {
            out,
            seen: counts.events_finished,
            start: counts,
        }
    }

    fn poll(&mut self, sim: &Sim) {
        use std::io::Write;
        let wx = sim.world().weather();
        if wx.counts.events_finished == self.seen {
            return;
        }
        self.seen = wx.counts.events_finished;
        let (Some(out), Some(e)) = (self.out.as_mut(), wx.last_finished()) else {
            return;
        };
        writeln!(
            out,
            "{},{},{:?},{:?},{:.4},{:.3},{:.4},{},{:.5},{:.4}",
            e.start_tick,
            e.end_tick,
            e.mode,
            e.cause,
            e.rh,
            e.temperature_c,
            e.day_phase,
            e.since_previous_s.map_or(String::new(), |s| format!("{s:.1}")),
            e.volume_m3,
            e.moisture,
        )
        .expect("the weather log");
        // A few rows an hour: flush each, so a run cut short keeps its log.
        out.flush().expect("the weather log");
    }

    fn summary(&mut self, sim: &Sim) {
        use std::io::Write;
        if let Some(out) = self.out.as_mut() {
            out.flush().expect("the weather log");
        }
        let (c, s) = (sim.world().weather().counts, self.start);
        let d = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let q = |a: [f64; 4], b: [f64; 4]| [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]];
        let g = |a: [u64; 3], b: [u64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let by_mode = d(c.rain_by_mode_m3, s.rain_by_mode_m3);
        let by_quarter = q(c.rain_by_quarter_m3, s.rain_by_quarter_m3);
        eprintln!(
            "weather: drizzles={} showers={} downpours={} forced={} gap_blocked={:?} \
             strikes={} rain_mode_m3={:.3}/{:.3}/{:.3} rain_quarter_m3={:.3}/{:.3}/{:.3}/{:.3} \
             max_rh={:.3}",
            c.drizzles - s.drizzles,
            c.showers - s.showers,
            c.downpours - s.downpours,
            c.forced - s.forced,
            g(c.gap_blocked, s.gap_blocked),
            c.strikes - s.strikes,
            by_mode[0],
            by_mode[1],
            by_mode[2],
            by_quarter[0],
            by_quarter[1],
            by_quarter[2],
            by_quarter[3],
            c.max_rh,
        );
    }
}

/// The reachability readout's lines on stderr (`tag <lineage>: ...`) and, with vitals asked,
/// `file` beside them.
fn reach_report(reach: &[habitat::Reach; Founder::COUNT], tag: &str, dir: Option<&str>, file: &str) {
    let mut tsv = format!("{}\n", habitat::Reach::TSV_HEADER);
    for (f, r) in Founder::ALL.iter().zip(reach.iter()) {
        if r.flyer {
            eprintln!("{tag} {}: flyer, bodies={}", f.name(), r.bodies);
        } else {
            eprintln!(
                "{tag} {}: largest {:.1}% of {} faces ({} components), food in {} components{}, bodies {}/{} in largest",
                f.name(),
                100.0 * r.largest_share,
                r.faces,
                r.components,
                r.food_components,
                if r.largest_has_food { " incl. largest" } else { "" },
                r.bodies_in_largest,
                r.bodies
            );
        }
        tsv.push_str(&r.tsv_row(*f));
        tsv.push('\n');
    }
    if let Some(dir) = dir {
        let path = std::path::Path::new(dir).join(file);
        if let Err(e) = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&path, tsv)) {
            eprintln!("could not write {}: {e}", path.display());
        }
    }
}

/// `save=<dir>` and `save_min=<m>`: where and when the run writes itself once.
struct SaveAt {
    dir: std::path::PathBuf,
    minute: Option<u64>,
    /// `save_also=<dir>@<m>`: further saves, each at its own minute.
    also: Vec<(std::path::PathBuf, u64)>,
}

impl SaveAt {
    fn from_args(args: &[String]) -> Option<SaveAt> {
        let arg = |k: &str| args.iter().find_map(|a| a.strip_prefix(k));
        let minute = arg("save_min=").map(|m| m.parse().expect("save_min=<sim minute>"));
        let also: Vec<(std::path::PathBuf, u64)> = args
            .iter()
            .filter_map(|a| a.strip_prefix("save_also="))
            .map(|v| {
                let (dir, m) = v.rsplit_once('@').expect("save_also=<dir>@<sim minute>");
                (dir.into(), m.parse().expect("save_also=<dir>@<sim minute>"))
            })
            .collect();
        let Some(dir) = arg("save=") else {
            assert!(minute.is_none(), "save_min= needs save=<dir>");
            assert!(also.is_empty(), "save_also= needs save=<dir>");
            return None;
        };
        Some(SaveAt {
            dir: dir.into(),
            minute,
            also,
        })
    }

    /// `save=` at its minute and every `save_also=` whose minute this is.
    fn at_minute(&self, sim: &Sim, minute: u64, save_min: Option<u64>) {
        if save_min == Some(minute) {
            Self::write(&self.dir, sim, minute);
        }
        for (dir, m) in &self.also {
            if *m == minute {
                Self::write(dir, sim, minute);
            }
        }
    }

    /// The three layers' own envelopes and the minute, as `voxel_dense` lays them out.
    fn write(d: &std::path::Path, sim: &Sim, minute: u64) {
        let (world, flora, fauna) = sim.layers();
        std::fs::create_dir_all(d).unwrap_or_else(|e| panic!("save dir {}: {e}", d.display()));
        let put = |name: &str, bytes: Vec<u8>| {
            std::fs::write(d.join(name), bytes)
                .unwrap_or_else(|e| panic!("writing {}: {e}", d.join(name).display()))
        };
        put("world.bin", cubarium_voxel::savefile::compress(&world.save()));
        put("flora.bin", cubarium_voxel::savefile::compress(&cubarium_voxel_flora::snapshot::encode(flora)));
        put("fauna.bin", cubarium_voxel::savefile::compress(&fauna.save()));
        put("minute", minute.to_string().into_bytes());
        eprintln!(
            "saved {} at minute {minute}: stands {} animals {}",
            d.display(),
            flora.view().stands.len(),
            fauna.view().animals.len()
        );
    }
}

/// `genome=FILE` and its `gene=NAME=VALUE`s: the file's text and the values.
fn genome_args(args: &[String]) -> Option<(String, Vec<(String, f64)>)> {
    let genes: Vec<(String, f64)> = args
        .iter()
        .filter_map(|a| a.strip_prefix("gene="))
        .map(|g| cubarium_voxel_sim::params::parse_gene_arg(g).unwrap_or_else(|e| panic!("{e}")))
        .collect();
    let path = args.iter().find_map(|a| a.strip_prefix("genome="));
    assert!(path.is_some() || genes.is_empty(), "gene= needs genome=FILE");
    path.map(|p| {
        let text = std::fs::read_to_string(p).unwrap_or_else(|e| panic!("genome={p}: {e}"));
        (text, genes)
    })
}

/// The genome's `set=`s over `base`; with `expand=OUT`, the expanded genome goes to `OUT`,
/// the `set=` lines to stdout, and the process exits.
fn genome_or_expand(base: &Params, text: &str, genes: &[(String, f64)], expand: Option<&str>) -> Vec<String> {
    let (g, sets) = cubarium_voxel_sim::params::genome_sets(base, text, genes)
        .unwrap_or_else(|e| panic!("genome: {e}"));
    if let Some(out) = expand {
        std::fs::write(out, g.to_toml("expanded by voxel_census expand=; values as given by gene="))
            .unwrap_or_else(|e| panic!("expand={out}: {e}"));
        for s in &sets {
            println!("set={s}");
        }
        std::process::exit(0);
    }
    eprintln!("genome: {} ({} set=s)", g.describe(), sets.len());
    sets
}

/// `load=<dir>`: a saved run, re-assembled the way the founding arms assemble a new one.
/// The world's shape, water and seed live in the file, so the generation arguments are
/// refused rather than silently ignored.
fn load_run(
    dir: &std::path::Path,
    args: &[String],
    policies: &[(Founder, std::path::PathBuf)],
    sets: &[String],
    genome: Option<&(String, Vec<(String, f64)>)>,
    expand: Option<&str>,
    write_params: &dyn Fn(&Params),
) -> (Sim, u64, SummaryStart) {
    let shaping: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| {
            ["preset=", "config=", "seed="].iter().any(|k| a.starts_with(k))
                || ["generated", "closed", "nofauna"].contains(a)
        })
        .collect();
    assert!(
        shaping.is_empty(),
        "load= resumes a saved world; {shaping:?} only shape a new one — drop them"
    );
    // The one safe load: every body's heuristic back, and a lineage the save ran on a
    // policy refused unless this run explicitly supplies it (`policy=`).
    let driven_by_policy = cubarium::voxel::policy_founders(policies);
    // `refound=1`: a save whose animals this build cannot read loads with them re-founded on
    // a fresh layer of this build's default animal config (SAVE-REFOUND); without it, refused.
    let saved = if args.iter().any(|a| a == "refound=1") {
        let fresh = cubarium_voxel_fauna::FaunaConfig::default();
        let (saved, report) = cubarium_voxel_sim::saved::load_refounding(dir, &driven_by_policy, &fresh)
            .unwrap_or_else(|e| panic!("load: {e}"));
        if let Some(r) = &report {
            eprintln!("load {}: {}", dir.display(), cubarium_session::load_note(r));
        }
        saved
    } else {
        cubarium_voxel_sim::saved::load(dir, &driven_by_policy).unwrap_or_else(|e| panic!("load: {e}"))
    };
    // Take the saved history before config overrides, policy installs or scenario edits.
    let summary_start = SummaryStart {
        fauna: *saved.fauna.view().ledger,
        flora: saved.flora.view().ledger.clone(),
        loaded: true,
    };
    let (mut world, flora, mut fauna, minute) = (saved.world, saved.flora, saved.fauna, saved.minute);
    for arg in args {
        if let Some(value) = arg.strip_prefix("water_backend=") {
            let backend = match value {
                "cpu" => cubarium_voxel::WaterBackend::Cpu,
                "gpu" => cubarium_voxel::WaterBackend::Gpu,
                _ => panic!("water_backend= needs cpu or gpu"),
            };
            world.set_water_backend(backend);
        }
        if let Some(value) = arg.strip_prefix("water_sleep=") {
            let enabled = match value {
                "on" => true,
                "off" => false,
                _ => panic!("water_sleep= needs on or off"),
            };
            world.set_water_sleep(cubarium_voxel::WaterSleep { enabled, ..world.config().water_sleep });
        }
        if let Some(value) = arg.strip_prefix("water_deadband=") {
            let cells: f64 = value.parse().expect("water_deadband= needs a number");
            assert!(cells.is_finite() && cells >= 0.0, "water_deadband= needs finite nonnegative cells");
            world.set_free_flow_deadband(cells);
        }
    }
    eprintln!(
        "loaded {} at minute {minute}: {}x{}x{} stands {} animals {}",
        dir.display(),
        world.config().width,
        world.config().height,
        world.config().depth,
        flora.view().stands.len(),
        fauna.view().animals.len()
    );
    // `set=` over the loaded layers: resolved over the save's own configs, the plant
    // values in their authored unit and rescaled to the world's cell size as a fresh run
    // would ([`Params::over_loaded`]).
    let mut flora = flora;
    // The genome decodes over the save's own configs, then goes in as `set=`s.
    let mut all: Vec<String> = Vec::new();
    if let Some((text, genes)) = genome {
        let base = Params {
            world: world.config().clone(),
            flora: flora.config().clone().authored(),
            fauna: fauna.config().clone(),
        };
        all = genome_or_expand(&base, text, genes, expand);
    }
    all.extend(sets.iter().cloned());
    let sets = &all[..];
    let loaded = Params::over_loaded(world.config().clone(), flora.config(), fauna.config().clone(), sets)
        .unwrap_or_else(|e| panic!("the parameter set: {e}"));
    if !sets.is_empty() {
        let plants = cubarium_voxel_flora::registry();
        let animals = cubarium_voxel_fauna::registry();
        for s in sets {
            let path = s.split_once('=').map_or(s.as_str(), |(p, _)| p);
            let shown = if path.starts_with("flora.") {
                plants.get(&loaded.flora, path).map(|v| format!("{v} at {} m", world.config().voxel_m))
            } else {
                animals.get(fauna.config(), path).map(|v| format!("was {v}"))
            };
            eprintln!("set {s} ({})", shown.unwrap_or_else(|e| e));
        }
        flora.replace_config(loaded.flora.clone()).unwrap_or_else(|e| panic!("set= flora: {e}"));
        fauna.replace_config(loaded.params.fauna.clone()).unwrap_or_else(|e| panic!("set= fauna: {e}"));
        // The drivers read the animal config when installed: put them back on the new one.
        cubarium_voxel_sim::saved::restore(&mut fauna, &driven_by_policy)
            .unwrap_or_else(|e| panic!("load: {e}"));
    }
    write_params(&loaded.params);
    install_founders_with(&mut fauna, policies).expect("the explicit founder policies validate");
    let sim = Sim::ambient(world, flora, fauna, SimConfig::experiment());
    (sim, minute, summary_start)
}

/// The `phases:` line on stderr, once a simulated minute: that minute's milliseconds per
/// tick by phase. Water is the sum of its leaves on the chained tick and the leg's own
/// total on the overlapped one. Measurement only.
#[derive(Default)]
struct PhaseWindow {
    act: cubarium_voxel_fauna::act_profile::Window,
    nanos: Vec<u64>,
    cone: [u64; 3],
    /// FAUNA-PAR: the per-rule counters at the last report (`profile::rules::read`).
    rules: Vec<[u64; 3]>,
}

impl PhaseWindow {
    fn report(&mut self, minute: u64, sim: &Sim, tick_ms: f64) {
        use cubarium_voxel::profile::{Phase, nanos};
        self.act.report(minute, TICKS_PER_MIN);
        let now: Vec<u64> = Phase::ALL.iter().map(|p| nanos(*p)).collect();
        if self.nanos.len() != now.len() {
            self.nanos = vec![0; now.len()];
        }
        let ms = |p: Phase| {
            now[p.index()].saturating_sub(self.nanos[p.index()]) as f64 / TICKS_PER_MIN as f64 / 1e6
        };
        let leaves = [
            Phase::Rain,
            Phase::Evaporate,
            Phase::Infiltrate,
            Phase::Fall,
            Phase::Exchange,
            Phase::Drain,
            Phase::WaterTable,
            Phase::Spring,
            Phase::Outlet,
        ];
        let overlap = sim.config().overlap;
        let water: f64 = if overlap {
            ms(Phase::WaterLeg)
        } else {
            leaves.iter().map(|p| ms(*p)).sum()
        };
        let split = sim.config().overlap_split();
        eprintln!(
            "phases: min={minute} overlap={} split={}:{} tick_ms={tick_ms:.3} begin={:.3} read_copy={:.3} \
             water={water:.3} exchange={:.3} flora={:.3} light={:.3} drink={:.3} grow={:.3} \
             cover={:.3} fauna={:.3} sense={:.3} settle={:.3}",
            u8::from(overlap),
            split.0,
            split.1,
            ms(Phase::Begin),
            ms(Phase::ReadCopy),
            ms(Phase::Exchange),
            ms(Phase::FloraStep),
            ms(Phase::Light),
            ms(Phase::Drink),
            ms(Phase::Grow),
            ms(Phase::Cover),
            ms(Phase::FaunaStep),
            ms(Phase::FaunaSense),
            ms(Phase::Settle),
        );
        // The plant step phase by phase (`Cover` is its prep and its growth together).
        let flora = [
            ("prune", Phase::Prune),
            ("sky", Phase::SkyCache),
            ("cover", Phase::Cover),
            ("drown", Phase::Drown),
            ("light", Phase::Light),
            ("drink", Phase::Drink),
            ("feed", Phase::Feed),
            ("grow", Phase::Grow),
            ("decompose", Phase::Decompose),
            ("seed_bank", Phase::SeedBank),
            ("propagate", Phase::Propagate),
            ("crowns", Phase::Crowns),
        ];
        let mut line = format!(
            "flora: min={minute} overlap={} total={:.3}",
            u8::from(overlap),
            ms(Phase::FloraStep)
        );
        for (name, p) in flora {
            line.push_str(&format!(" {name}={:.3}", ms(p)));
        }
        eprintln!("{line} stands={}", sim.flora().view().stands.len());
        let fauna = [
            ("terrain", Phase::FaunaTerrain),
            ("maintenance", Phase::FaunaMaintenance),
            ("field", Phase::FaunaField),
            ("sense", Phase::FaunaSense),
            ("windows", Phase::FaunaWindows),
            ("observe", Phase::FaunaObserve),
            ("reflex", Phase::FaunaReflex),
            ("remote", Phase::FaunaRemote),
            ("window_read", Phase::FaunaWindowRead),
            ("window_lay", Phase::FaunaWindowLay),
            ("light", Phase::FaunaLight),
            ("nectar", Phase::FaunaNectar),
            ("act", Phase::FaunaAct),
            ("births", Phase::FaunaBirths),
            ("deaths", Phase::FaunaDeaths),
            ("burrs", Phase::FaunaBurrs),
            // ECS-S1b: the roster/component syncs and the barrier (the barrier is outside
            // `total`).
            ("sync", Phase::FaunaSync),
        ];
        let mut line = format!("fauna: min={minute} total={:.3}", ms(Phase::FaunaStep));
        for (name, p) in fauna {
            line.push_str(&format!(" {name}={:.3}", ms(p)));
        }
        eprintln!("{line} animals={}", sim.fauna().view().animals.len());
        {
            use cubarium_voxel::profile::{Count, count};
            let c = [count(Count::ConeRays), count(Count::ConeCells), count(Count::ConeEmptyCells)];
            let d: Vec<f64> =
                (0..3).map(|k| c[k].saturating_sub(self.cone[k]) as f64 / TICKS_PER_MIN as f64).collect();
            eprintln!(
                "cone: min={minute} cone_ms={:.3} fruit_ms={:.3} rays={:.0} cells={:.0} empty={:.0} \
                 empty_share={:.3} cells_per_ray={:.2}",
                ms(Phase::FaunaCone),
                ms(Phase::FaunaConeFruit),
                d[0],
                d[1],
                d[2],
                if d[1] > 0.0 { d[2] / d[1] } else { 0.0 },
                if d[0] > 0.0 { d[1] / d[0] } else { 0.0 },
            );
            self.cone = c;
        }
        // FAUNA-PAR: the controller stage's write side rule by rule, and the births' parts:
        // `name=ms_per_tick/bodies_run_per_tick/bodies_taken_per_tick`.
        {
            use cubarium_voxel::profile::rules::{Rule, read};
            let now: Vec<[u64; 3]> = Rule::ALL.iter().map(|r| read(*r)).collect();
            if self.rules.len() != now.len() {
                self.rules = vec![[0; 3]; now.len()];
            }
            let t = TICKS_PER_MIN as f64;
            let mut rules = format!("fauna-rules: min={minute}");
            let mut births = format!("fauna-births: min={minute}");
            for (k, r) in Rule::ALL.iter().enumerate() {
                let d: Vec<f64> = (0..3).map(|j| now[k][j].saturating_sub(self.rules[k][j]) as f64).collect();
                let item = format!(" {}={:.3}/{:.1}/{:.1}", r.name(), d[0] / t / 1e6, d[1] / t, d[2] / t);
                if r.is_birth() {
                    births.push_str(&item);
                } else {
                    rules.push_str(&item);
                }
            }
            eprintln!("{rules}");
            eprintln!("{births}");
            self.rules = now;
        }
        // FAUNA-GROW: with `CUB_ORACLE=1`, the indexed queries' equality checks against the
        // scans they replaced, cumulative: `name=checks/differences`.
        if cubarium_voxel::profile::oracle::on() {
            use cubarium_voxel::profile::oracle::{Check, read};
            let mut line = format!("oracle: min={minute}");
            for c in Check::ALL {
                let [n, d] = read(*c);
                line.push_str(&format!(" {}={n}/{d}", c.name()));
            }
            eprintln!("{line}");
            let [pairs, gap, old_only, new_only] = cubarium_voxel::profile::oracle::water_walk_gap();
            eprintln!("oracle-water: min={minute} different_pairs={pairs} old_minus_new_steps={gap} old_only={old_only} new_only={new_only}");
        }
        self.nanos = now;
    }
}

/// The seed-bank line on stderr, once a simulated hour: how many sites hold a bank,
/// recruits so far, and the SeedBank / Propagate phases' cost per
/// tick over the hour just past. Measurement only.
#[derive(Default)]
struct SeedWindow {
    nanos: [u64; 3],
    calls: [u64; 3],
}

impl SeedWindow {
    fn report(&mut self, tick: u64, sim: &Sim, start: &SummaryStart) {
        use cubarium_voxel::profile::{Phase, calls, nanos};
        let f = sim.flora().view();
        let ledger = start.flora(f.ledger);
        let sites = f.ground.iter().filter(|g| !g.seeds.is_empty()).count();
        let mut ms = [0.0; 3];
        for (i, p) in [Phase::SeedBank, Phase::Propagate, Phase::FloraStep]
            .into_iter()
            .enumerate()
        {
            let (n, c) = (nanos(p), calls(p));
            let dc = c.saturating_sub(self.calls[i]).max(1);
            ms[i] = n.saturating_sub(self.nanos[i]) as f64 / dc as f64 / 1e6;
            self.nanos[i] = n;
            self.calls[i] = c;
        }
        eprintln!(
            "seedbank: h={:.2} bank_sites={sites} ground={} stands={} establishments={} \
             seed_bank_ms={:.4} propagate_ms={:.4} flora_ms={:.3}",
            tick as f64 / (3600.0 * f64::from(TICK_HZ)),
            f.ground.len(),
            f.stands.len(),
            ledger.establishments,
            ms[0],
            ms[1],
            ms[2],
        );
        // Package S's counters: per species, g seeds germinated, c runner/rhizome
        // daughters, l seeds landed in a bank, d seeds died in it, x spore/water seeds
        // that found no ground; and the whole seeds banked now.
        let l = &ledger;
        let mut modes = String::new();
        for s in Plant::ALL {
            let i = s.index();
            let (g, c, ld, d, x) = (
                l.seeds_germinated[i],
                l.clonal_births[i],
                l.seeds_landed[i],
                l.seeds_died[i],
                l.seeds_lost[i],
            );
            if g + c + ld + d + x > 0 {
                modes.push_str(&format!(" {}:g{g}/c{c}/l{ld}/d{d}/x{x}", s.name()));
            }
        }
        let banked: f64 = f
            .ground
            .iter()
            .flat_map(|g| g.seeds.iter())
            .map(|c| {
                let sc = f.config.species(c.species);
                c.organic / (sc.alive_min / sc.propagule_split[0])
            })
            .sum();
        eprintln!(
            "seedmodes: h={:.2} banked_seeds={banked:.0}{modes}",
            tick as f64 / (3600.0 * f64::from(TICK_HZ))
        );
        // Succession (package SU), measurement only and named here rather than read off
        // config roles so the same line runs on a build before them: the woody species'
        // share of stands and of standing foliage, the ground covers' share, and the
        // ground covers the woody seedlings overtopped.
        let woody = [Plant::Bloomcrown, Plant::Vaulttree, Plant::Lanternberry];
        let cover = [Plant::Springturf, Plant::Velvetpad, Plant::Stonecushion];
        let (mut n, mut nw, mut nc) = (0.0f64, 0.0f64, 0.0f64);
        let (mut p, mut pw, mut pc) = (0.0f64, 0.0f64, 0.0f64);
        for st in f.stands {
            n += 1.0;
            p += st.foliage;
            if woody.contains(&st.species) {
                nw += 1.0;
                pw += st.foliage;
            }
            if cover.contains(&st.species) {
                nc += 1.0;
                pc += st.foliage;
            }
        }
        // The ground-cover field's foliage counts as cover foliage (GROUNDCOVER-1), and its
        // cover in faces as one-face cover stands (GROUNDCOVER-2: stand-equivalents).
        let field_p: f64 = cover.iter().map(|&s| f.field.totals(s).foliage).sum();
        let field_n: f64 = cover.iter().map(|&s| f.field.totals(s).faces).sum();
        p += field_p;
        pc += field_p;
        n += field_n;
        nc += field_n;
        let share = |a: f64, b: f64| if b > 0.0 { a / b } else { 0.0 };
        eprintln!(
            "succession: h={:.2} stands={n:.0} woody={:.3} woody_foliage={:.3} cover={:.3} \
             cover_foliage={:.3} overtopped={}",
            tick as f64 / (3600.0 * f64::from(TICK_HZ)),
            share(nw, n),
            share(pw, p),
            share(nc, n),
            share(pc, p),
            overtopped(l),
        );
    }
}

/// The ground-cover species (GROUNDCOVER-1's census columns), named as the succession line
/// names them.
const GC_SPECIES: [Plant; 3] = [Plant::Springturf, Plant::Velvetpad, Plant::Stonecushion];

/// Ground covers overtopped so far (package SU's ledger counter).
fn overtopped(l: &cubarium_voxel_flora::FloraLedger) -> u64 {
    l.overtopped.iter().sum()
}

/// Wild lineages with an active water budget (`water_need_m3_per_day > 0`, excluding `Colonist`).
fn drinking_lineages(cfg: &cubarium_voxel_fauna::FaunaConfig) -> impl Iterator<Item = Founder> + '_ {
    Founder::ALL
        .into_iter()
        .filter(|&f| f != Founder::Colonist && cfg.founder(f).water_need_m3_per_day > 0.0)
}

/// The CSV header: `sim_min`, then per plant species `stands_<name>`, then per animal
/// species `animals_<name>` and `body_<name>`, then per founder lineage its count, mean
/// body, standing eggs and gestating bodies, then the ledger counters, then `litter`.
fn print_header(fauna_cfg: &cubarium_voxel_fauna::FaunaConfig) {
    println!("{}", header_line(fauna_cfg));
}

fn header_line(fauna_cfg: &cubarium_voxel_fauna::FaunaConfig) -> String {
    let mut header = String::from("sim_min");
    for s in Plant::ALL {
        header.push_str(&format!(",stands_{}", s.name()));
    }
    for s in Beast::ALL {
        header.push_str(&format!(",animals_{}", s.name()));
        header.push_str(&format!(",body_{}", s.name()));
    }
    for f in Founder::ALL {
        header.push_str(&format!(",founders_{}", f.name()));
        header.push_str(&format!(",body_{}", f.name()));
        // The eggs of that lineage standing in the world and the bodies of it
        // gestating: a lineage with no living body but a clutch on the ground has not
        // gone extinct yet, and the count alone could not say so.
        header.push_str(&format!(",eggs_{}", f.name()));
        header.push_str(&format!(",gestating_{}", f.name()));
        header.push_str(&format!(",dispersed_{}", f.name()));
    }
    header.push_str(",flora_births,flora_deaths,fauna_births,fauna_deaths,fauna_hatched,litter");
    header.push_str(",stored,atmosphere,rain_events,residual");
    header.push_str(",fixed_in,consumed_organic,standing_foliage");
    for s in Plant::ALL {
        header.push_str(&format!(",donors_{}", s.name()));
    }
    // The water's own reading: the lake's mean surface in voxels (`y + free` of its open
    // surface cells), its volume and visible area, and the in-world stores beside it.
    header.push_str(",lake_level_v,lake_m3,lake_m2,free_m3,pore_m3,aquifer_m3,tick_ms");
    // Package SM: sites holding a seed bank, the banked sites armed to sprout at their next
    // check, and every support face in the world, the share's denominator.
    header.push_str(",banked_sites,sprouting_sites,support_sites");
    // Package mobility: deaths by cause per lineage, cumulative.
    for f in Founder::ALL {
        header.push_str(&format!(",starved_{0},drowned_{0}", f.name()));
    }
    // Package mobility's movement counters per lineage, cumulative: walls climbed to the
    // top, cliffs climbed to the foot, founder-ticks on a face and alive, ledge steps up
    // and down.
    for f in Founder::ALL {
        header.push_str(&format!(
            ",ascents_{0},descents_{0},wall_ticks_{0},alive_ticks_{0},ledges_up_{0},ledges_down_{0}",
            f.name()
        ));
    }
    // WX1's weather, cumulative counts since the world began.
    header.push_str(
        ",temp_c,rh,mode,fog,rain_in,drizzles,showers,downpours,forced,gap_blocked,strikes,day_phase,stream_m3_s,moist",
    );
    // WX4: how many of each lineage are asleep at the sample.
    for f in Founder::ALL {
        header.push_str(&format!(",asleep_{}", f.name()));
    }
    // Predation (P1), per lineage: strikes, hits and dodges by the striker's lineage;
    // wound units healed; deaths killed (by any lineage); bodies fed (eating latch off) and
    // wounded now; carrion eaten; eggs laid and hatched — all cumulative but the two
    // "now" counts. Then kills by killer and prey lineage, and the world's carrion
    // stock, carcass records, dormant eggs, eggs died and eggs buried.
    for f in Founder::ALL {
        header.push_str(&format!(
            ",strikes_{0},hits_{0},dodges_{0},healed_{0},killed_{0},fed_{0},wounded_{0},carrion_eaten_{0},eggs_laid_{0},eggs_hatched_{0}",
            f.name()
        ));
    }
    // HUNT-ESCAPE (2026-10-10): strikes begun on bellwings by each ground hunter (the kills
    // are `kills_*_bellwing`), the bellwings' escape bursts and the snaps that closed on air
    // because of one, and the grown lanternjaws' counter-strikes on their attackers and the
    // wound they dealt, all cumulative.
    header.push_str(",struck_chorister_bellwing,struck_seedporter_bellwing,struck_lanternjaw_bellwing");
    header.push_str(",flushes_bellwing,escapes_bellwing,counters_lanternjaw,counter_wound_lanternjaw");
    for killer in Founder::ALL {
        for prey in Founder::ALL {
            header.push_str(&format!(",kills_{}_{}", killer.name(), prey.name()));
        }
    }
    header.push_str(",carrion,carcasses,dormant_eggs,eggs_died,eggs_buried");
    // Parasite hatchlings: riders on a host now, then cumulative riders attached,
    // drop-offs at the detach size and riders freed by their host's departure.
    header.push_str(",riders_now,riders_attached,rider_dropoffs,riders_freed");
    // LJ-HOSTSWITCH (2026-10-10): outgrown riders that set out for a bigger host, the new
    // hosts taken and the give-ups (cumulative this session), and those looking now.
    header.push_str(",host_switch_tried,host_switches,host_switch_gave_up,host_seekers");
    // Flowering and fruiting (plants-flowering-vines 2026-10-03): the latticevine's
    // covered faces (on walls, on undersides) and its spurs by phase, the organic matter
    // in its flowers and beads; bloomcrowns holding nectar and lanternberries hanging
    // fruit, and the organic matter in each.
    header.push_str(",vines,vine_faces,vine_wall_faces,vine_under_faces,vine_buds,vine_flowers,vine_fruits");
    header.push_str(",vine_nectar,vine_fruit,bloom_in_nectar,bloom_nectar,lantern_in_fruit,lantern_fruit");
    // FLOWER-FRUIT (2026-10-09): lanternberries in flower now; pollinator visits booked to
    // stands and to vine faces, crops set unvisited (the floor) and visited, the fruit they
    // set at, the fruit's overhead respired (all cumulative); the seedporters' fruit eaten,
    // stands and vines (cumulative, organic).
    header.push_str(",lantern_in_flower,flower_visits_stand,flower_visits_vine,crops_set_floor,crops_set_visited");
    header.push_str(",fruit_set_floor,fruit_set_visited,fruit_overhead,fruit_eaten_seedporter,fruit_eaten_seedporter_stand,fruit_eaten_seedporter_vine");
    // POLLINATION (2026-10-22): the per-bloom sip ledger, nectar sips by the kind of bloom
    // (cumulative), and the vine blooms in flower now (faces in flower grouped by bloom).
    header.push_str(",sips_bloomcrown,sips_lanternberry,sips_vine,sips_other_stand,vine_blooms_open");
    // NUTS (2026-10-12): vaulttree nuts hanging now and fallen uneaten (cumulative), the
    // seedporters' vaulttree fruit eaten (cumulative, organic), and the tree checks (session):
    // check walks set out on, crown visits, checks made, checks that found food, and the
    // bodies that made one.
    header.push_str(",nut_standing,nut_fell,fruit_eaten_seedporter_vaulttree");
    header.push_str(",tree_check_walks,tree_check_switches,tree_visits,tree_checks,tree_checks_found,tree_checkers,tree_check_give_ups");
    // ... the seedporters' climbs (cumulative) and the oldest check walk under way now, seconds
    // (a body steered by the check whose aimed host it has not reached).
    header.push_str(",sp_climbs,tree_check_oldest_s");
    // The woody contest's readouts (package CONTEST, 2026-10-05): the edible foliage
    // standing (above every layer's grazing floor), then plant deaths by cause for the
    // turf, the pad and the two woody species, cumulative.
    header.push_str(",edible_foliage");
    for s in CONTEST_SPECIES {
        for c in cubarium_voxel_flora::DeathCause::ALL {
            header.push_str(&format!(",died_{}_{}", c.name(), s.name()));
        }
    }
    // The contest itself (`FaceLayer::Under`): stands holding the place beneath now,
    // recruits that came up beside a cover, rises to the top place by crown height, and
    // deaths beneath (starved, and every cause), cumulative.
    for s in CONTEST_SPECIES {
        let n = s.name();
        header.push_str(&format!(",under_{n},recruits_{n},escapes_{n},under_starved_{n},under_died_{n}"));
    }
    // Curing (package DORMANCY, 2026-10-05): the turf cured now, and cures and wakes,
    // cumulative.
    header.push_str(",cured_springturf,cures_springturf,wakes_springturf");
    // Connected patches (MEADOW-3, 2026-10-06): the drained ground's faces now, and per
    // patch plant the largest patch in faces and as a share of the drained ground, and
    // the patches of at least `meadow_patch_min_faces`.
    header.push_str(",drained_faces");
    for (_, n) in PATCH_SPECIES {
        header.push_str(&format!(",{n}_patch_max,{n}_patch_share,{n}_patches"));
    }
    header.push_str(",dry_season,drained_root_water");
    // SCORE-V3: configured floor (not dry/support area), projected wooded floor,
    // second-largest connected vaulttree grove, and direct leaf growth/offtake books.
    header.push_str(",floor_area_m2,voxel_m,forest_floor_faces,forest_patch_second_max");
    header.push_str(",glowcap_lit_share,leaf_produced,leaf_eaten,vine_leaf_produced,vine_leaf_eaten");
    header.push_str(",rimling_eggs,rimling_young,rimling_landed,rimling_flying,rimling_emerged,rimling_emerged_organic");
    header.push_str(",rimling_leaf_eaten,rimling_leaf_stand,rimling_leaf_vine,rimling_leaf_field");
    for eater in ["seedporter", "colony", "browser", "skewgaze", "lanternjaw"] {
        header.push_str(&format!(",rimling_caught_{eater},rimling_caught_{eater}_organic"));
    }
    header.push_str(",skewgaze_pairs,skewgaze_grounds,skewgaze_nests,skewgaze_chicks,skewgaze_deliveries,skewgaze_delivered_organic");
    // THIRST-A (2026-12-08): per wild drinking lineage (`water_need_m3_per_day > 0`), cumulative
    // water credited from food (m3), water drunk (m3), thirst deaths, mean and maximum shortfall
    // in days of need over living bodies (empty with none alive), living bodies with the drinking
    // latch set, and cumulative cured leaf swallowed (dry kg); then world cured share of
    // springturf (stands and field cover in face-equivalents, empty with no springturf) and
    // living drinking-lineage bodies within 4 m (3D straight-line, wrap-aware, vertical distance
    // clamped to the free-water column) of free water at least 5 mm deep.
    for f in drinking_lineages(fauna_cfg) {
        let n = f.name();
        header.push_str(&format!(
            ",water_from_food_m3_{n},water_drunk_m3_{n},thirst_deaths_{n},thirst_mean_days_{n},thirst_max_days_{n},drinking_{n},cured_leaf_eaten_kg_{n}"
        ));
    }
    header.push_str(",springturf_cured_share,drinkers_near_water_4m");
    // BALANCE (2026-10-12), cumulative: the Veilhounds' tests begun, tests ending in a
    // commitment and hunts given up (the standoffs), and kicks landed by the loftstriders and
    // the kick-backs bites drew.
    header.push_str(",hound_tests,hound_test_commits,hound_give_ups,kicks_landed_loftstrider,kick_backs");
    // HOUND-KICKS (2026-10-15), cumulative since the load: the packs' hunts on loftstriders
    // begun, and of them those that ended with the pack giving up (topic 8's standoffs), once
    // per hunt, not per hound (`FaunaLedger::pack_standoffs_by_prey`).
    header.push_str(",pack_hunts_loftstrider,pack_standoffs_loftstrider");
    // LS-CALM (2026-10-16), cumulative since the load: of the loftstriders' kicks landed, those
    // on a body hunting by its own bookkeeping (`FaunaLedger::kicks_at_hunters_by_founder`).
    header.push_str(",kicks_at_hunters_loftstrider");
    // SCENT-CARRION (2026-10-22), cumulative since the load: hunters' samples on a carrion
    // trail, trails that found a carcass, trails given up.
    header.push_str(",carrion_trail_samples,carrion_trail_finds,carrion_trail_give_ups");
    // LARVA (2026-10-12, design/larva-nuts-plan-2026-10-12.md §7): larvae standing on vines
    // and vaulttrees now (eggs included) and their tissue; then cumulative: eggs laid into the
    // field, adults emerged, larvae dead in the background, eaten by seedporters (count and
    // organic) and by browsers, leaf the larvae ate (organic), and larvae lost with a host or
    // starved.
    header.push_str(",larvae_vine,larvae_vaulttree,larva_mass,larva_eggs_in,larvae_emerged,larva_died_background");
    header.push_str(",larva_eaten_seedporter,larva_eaten_seedporter_organic,larva_eaten_browser,larva_leaf_eaten,larva_died_host,larva_died_starved,larva_pool");
    // BW-COVER (2026-11-04): cumulative larvae eaten on crowns by any eater, the sum of their
    // host crown's fullness at each take, and those eaten on a crown under half full; then now,
    // the larva-weighted mean fullness of the crowns holding larvae and the mean cover over all.
    header.push_str(",larva_eaten_crown,larva_eaten_crown_fullness,larva_eaten_thin,larva_crown_fullness,larva_cover");
    // Occupied crowns, eggs plus larvae per occupied crown (mean/maximum), and occupied
    // crowns with unpaid upkeep at the last field step. Empty leafy crowns use the laying
    // rule's crown and ceiling checks without an individual adult's search radius.
    header.push_str(",larva_hosts,larva_per_host_mean,larva_per_host_max,larva_hosts_short,crowns_leafy_empty");
    // Per interval: mean horizontal metres from the adult to the trunk or vine laying
    // face, and affordable clutches with no host in range (one per adult until it lays).
    header.push_str(",lay_host_m_mean,lay_held");
    // ECO-BW (2026-11-30): per interval, adults whose laying flight waited for them to feed.
    header.push_str(",lay_fed_first");
    // CALF-PLACE (2026-10-13): the loftstrider calves now (a young of its mother,
    // `roam::young_of_mother`), those whose living mother is beyond `young.excursion_m` (ground
    // distance), those whose mother is gone, and the mean calf-to-mother distance, metres;
    // then this session's excursions begun and bleats; then, per lineage `f`, its hits on and
    // kills of a loftstrider calf, and its wounding hits on loftstriders and on Veilhounds
    // (`roam::HarmTally`; session counts, from 0 at a load).
    header.push_str(",ls_calves,ls_calves_far,ls_calves_orphan,ls_calf_dist_m,ls_excursions,ls_bleats");
    for f in Founder::ALL {
        header.push_str(&format!(",calf_wounds_{0}_loftstrider,calf_kills_{0}_loftstrider", f.name()));
    }
    for f in Founder::ALL {
        header.push_str(&format!(",wounds_{0}_loftstrider,wounds_{0}_{1}", f.name(), Founder::Chorister.name()));
    }
    // CALF-ROAM (2026-10-15): the farthest loftstrider calf from its living mother (ground,
    // metres) and the calves beyond their day sight of her (`senses.sight_m`); this session's
    // excursions ended, by why (`roam::End`); and the grown loftstriders asleep now, their mean
    // and nearest ground distance to a Veilhound den, metres (empty with none asleep or no den).
    header.push_str(",ls_calf_max_m,ls_calves_unseen");
    for e in cubarium_voxel_fauna::roam::End::ALL {
        header.push_str(&format!(",ls_exc_end_{}", e.name()));
    }
    header.push_str(",ls_asleep,ls_asleep_den_m,ls_asleep_den_min_m");
    // N-POOL (2026-10-14): per lineage, cumulative digested protein N into the absorbed-N
    // pool and N the pool built into reserve tissue, mineral units.
    for f in Founder::ALL {
        header.push_str(&format!(",n_absorbed_{0},n_built_{0}", f.name()));
    }
    // COLONY C4/C6 (design/colony-plan-2026-10-18.md §7): the tree-guard colonies now (count,
    // on trees and vines, workers, organic body, brood and swarm pools), then cumulative: larvae
    // killed (count, organic, on the home host or another in reach, on trees or vines), the
    // top-up in (sap, fruit), workers out (turnover, defence), buds, absconds, deaths
    // (`starved` counts every floor death, host-lost ones included, `aged` the life cap); the
    // hosts now (crowned vaulttrees and big vines, guarded or not, and the crowned share
    // guarded); colonies defending now and the bites they deterred; the larva ledger's colony
    // take; and the loftstriders' foliage bites by plant.
    header.push_str(",colonies,colonies_tree,colonies_vine,colony_workers,colony_body,colony_brood,colony_swarm_pool");
    header.push_str(",colony_kills,colony_kills_organic,colony_kills_home,colony_kills_reach,colony_kills_tree,colony_kills_vine");
    header.push_str(",colony_sap_in,colony_fruit_in,colony_turnover_out,colony_defend_out");
    header.push_str(",colony_buds,colony_absconds,colony_died_starved,colony_died_aged,colony_died_host_lost");
    header.push_str(",crowned_vaulttrees,crowned_guarded,big_vines,big_vines_guarded,crowned_guarded_share");
    header.push_str(",colony_defending,ls_bites_deterred,larva_eaten_colony,larva_eaten_colony_organic");
    header.push_str(",ls_foliage_bites_vaulttree,ls_foliage_bites_umbrellafrond,ls_foliage_bites_lanternberry");
    // COLONY C5, cumulative: colony samples by the intent held after them.
    header.push_str(",colony_held_forage,colony_held_defend,colony_held_bud");
    // COLONY-REACH: larvae (eggs + hatched) within some colony's reach (the kill code's
    // `forage_m` filter) and outside every one, by host kind; the big-vine threshold, the live
    // mean crowned tree and the five leafiest vines (m² of leaf); vines >= 20 m² and >= half the
    // mean crown; big vines a colony's reach covers or not; then the out-of-reach share if the
    // reach were forage_m/8/10/12/15 m (r*) and vines at or above a leaf floor also held a
    // colony (none, 20 m², half mean crown, 10 m², 5 m²).
    header.push_str(",reach_larvae_in_tree,reach_larvae_out_tree,reach_larvae_in_vine,reach_larvae_out_vine,reach_out_share");
    header.push_str(",big_vine_m2,mean_crown_m2,vine_top1_m2,vine_top2_m2,vine_top3_m2,vine_top4_m2,vine_top5_m2");
    header.push_str(",vines_ge_20m2,vines_ge_half_crown,big_vines_covered,big_vines_uncovered");
    for r in ["rnow", "r8", "r10", "r12", "r15"] {
        for n in ["none", "v20", "vhalf", "v10", "v5"] {
            header.push_str(&format!(",out_{r}_{n}"));
        }
    }
    // GROUNDCOVER-1 (2026-10-18): the ground covers' standing foliage, stands and field
    // together (comparable across the switch); per cover species the field's cover in faces
    // (comparable with one-face stand counts) and m², its foliage and its cured faces; the
    // field's cells; and the plant layer's ledger residuals (organic, mineral, energy),
    // relative as `staged::Residuals` takes them.
    header.push_str(",gc_foliage");
    for s in GC_SPECIES {
        let n = s.name();
        header.push_str(&format!(",cover_faces_{n},cover_m2_{n},cover_foliage_{n},cured_faces_{n}"));
    }
    header.push_str(",field_cells,flora_res_organic,flora_res_mineral,flora_res_energy");
    // GROUNDCOVER-2 (2026-10-19), per cover species: field cover gained by runners and by
    // seed and lost to every cause (faces, cumulative), and the seed density standing now
    // (organic).
    for s in GC_SPECIES {
        let n = s.name();
        header.push_str(&format!(",cover_runner_{n},cover_seeded_{n},cover_lost_{n},seed_density_{n}"));
    }
    // GROUNDCOVER-3 (2026-10-19): per cover species its foliage eaten (stands and field
    // alike, cumulative) and the bites taken of it; the field cells grazed to their floors
    // (shown stripped) and the field stocks' mean induced defence: local depletion.
    for s in GC_SPECIES {
        let n = s.name();
        header.push_str(&format!(",eaten_{n},bites_{n}"));
    }
    header.push_str(",field_stripped_cells,field_defence_mean");
    // VINE-SEEP (2026-10-19): vines dormant now; covered faces by the water of the wall cell
    // each clings to (available water at or above the vine's wet_water, below its dry_water,
    // and saturated: pore full, under the water table) and that water's mean over the faces;
    // water the vines drew this session through root boxes and through wall cells (m3; the
    // second only with flora.latticevine.seep_drinker on); glassfilm sites holding film and
    // the film's organic; and the world's transpiration less the plant layer's (m3, the water
    // ledgers' agreement, 0 when they close).
    header.push_str(",vines_dormant,vine_faces_wet,vine_faces_dry,vine_faces_sat,vine_wall_water");
    header.push_str(",vine_root_m3,vine_seep_m3,film_sites,film_organic,transpired_gap_m3");
    // ROCK-FOUNDING (2026-10-19): the wet-cliff map. Rock wall cells (rock with open air on
    // a side) above the water table, by the height of their centre above it (bands
    // 0-0.5, 0.5-1, 1-2, 2-4 and 4+ m), within 3 m of the spring, and roofed (open air
    // somewhere above them in their column): each class's mean available water (capped at
    // 1, as a vine reads it), and the covered vine faces clinging to that class. Then all
    // such walls' shares wet (>= the vine's wet_water) and dry (< its dry_water).
    for b in WALL_BANDS {
        header.push_str(&format!(",wall_aw_{b},vine_on_{b}"));
    }
    header.push_str(",wall_aw_spring,vine_on_spring,wall_aw_roofed,vine_on_roofed,wall_cells,wall_wet,wall_dry");
    // CORE-SEASON (2026-10-19): the cloud stage and the Core. The cloud store and the Core's
    // reservoir (m3); the whole sky's RH (vapour and cloud over what the air holds); the drawn
    // cloud cover; the season's warmth (degC); the cloud's own rain (mode, m/s over the sky);
    // then cumulative ledger terms (m3): evaporation, transpiration, the outlet, rain out of the
    // sky, of it out of the cloud, condensed, cloud burned off, the Core's seep and pump.
    header.push_str(",cloud_m3,reservoir_m3,sky_rh,cloud_cover,season_c,cloud_mode,cloud_rain_m_s");
    header.push_str(",evap_out,transp_out,outlet_out,atm_out,cloud_rain,condensed,cloud_evap,core_seep,core_pumped");
    // ECO-REBALANCE DRY-SOIL (2026-12-11): of evap_out, the pore water the dry season's sun took
    // out of exposed topsoil (cumulative m3; evap_out less this is the free water's).
    header.push_str(",soil_evap_out");
    // ECO-REBALANCE DRY-AIR (2026-12-11): what the Core drew out of the dry season's sky into its
    // reservoir to hold the air desert-dry (cumulative m3; also in atm_out, which less this and
    // the stream's re-entry is the rain).
    header.push_str(",core_drawn");
    // ECO-REBALANCE WET-BREAK (2026-12-14): of that, what the Core breathed back into the sky
    // once the dry season ended (cumulative m3). core_drawn less this is what it still owes.
    header.push_str(",core_returned");
    // BLOOMCROWN-FRUIT (2026-10-22): the fruit lines per fruiting species (`fruit_set_*` above
    // lump them): crops set unvisited and visited, the fruit they set at, made, fallen
    // uneaten and sown from the fall (all cumulative, organic), eaten by animals (cumulative),
    // hanging now, and stands in flower now.
    for sp in FRUIT_SPECIES {
        let n = sp.name();
        header.push_str(&format!(
            ",{n}_crops_floor,{n}_crops_visited,{n}_fruit_set,{n}_fruit_made,{n}_fruit_fell,{n}_fruit_sown,{n}_fruit_eaten,{n}_fruit_hanging,{n}_in_flower"
        ));
    }
    header.push_str(",seed");
    header.push_str(&colony_manager::Driver::header());
    // SEED1-STUCK: per lineage, the bodies whose motor has refused the forward they held, and
    // that have stood still, for `STUCK_PRESSED_S` (`Fauna::stuck_by_founder`). Last, so no
    // column before it moves.
    for f in Founder::ALL {
        header.push_str(&format!(",pressed_stuck_{}", f.name()));
    }
    // Whole water budget (including the sky), in-world closure, and the complete books.
    header.push_str(",total_water_m3,water_ledger_error_m3");
    header.push_str(",table_head_m,water_expected_m3,water_sky_error_m3,water_cloud_error_m3,water_core_error_m3,water_cloud_m3,water_core_m3,water_ledger_json");
    // LJ-QUEST (2026-10-27), this process only (a continuation starts them at 0): lanternjaw
    // eggs hatched from laid eggs and from founding ones (an egg's serial below the ledger's
    // `eggs_buried` is a founding egg), hatchlings of laid eggs that reached adulthood, and
    // the hostless hatchlings that set out for a host, took one, went free, and look now.
    header.push_str(",lj_hatched_laid,lj_hatched_founding,lj_laid_recruits");
    header.push_str(",hatch_quests,hatch_quest_hosted,hatch_quest_gave_up,hatch_seekers");
    // ECO-LJ-YOUNG (2026-11-30), this process only: lanternjaw young hatched here that never had
    // a host (free scavengers from their quest's end), and of them the starved, the otherwise
    // dead (killed, drowned...) and the living.
    header.push_str(",lj_hostless_hatched,lj_hostless_starved,lj_hostless_died_other,lj_hostless_alive");
    // ARRIVAL (2026-12-03), per lineage: on the roster or not (`off`: founded at founding,
    // or not founded at all), `pending` or `arrived`; the world minute after founding it
    // arrived at (`nan` while pending); and what its last readiness check compared, kg a
    // year: the share of its foods' production (or its prey's yield) its group may take,
    // and what its group must take (`nan` before the first check). ARRIVAL-3: the bodies
    // that arrived (eggs, for an egg bank; 0 while pending).
    for f in Founder::ALL {
        let n = f.name();
        header.push_str(&format!(",arrival_{n},arrival_min_{n},arrival_bodies_{n},arrival_supply_{n},arrival_need_{n}"));
    }
    header.push_str(",veilhound_packs,veilhound_pairs,veilhound_loners,veilhound_strays,veilhound_dependants_by_group");
    // BONDS P4, saved with the world: Veilhound meetings begun, yields, chases begun and fights
    // begun, each counted by the hound that took the step (`FaunaLedger::meeting_*`). A Veilhound
    // killed by a hound's strike is `kills_chorister_chorister` above: no lineage's default prey
    // table holds the Veilhound, so a meeting's fight is the only hound-on-hound strike.
    header.push_str(",veilhound_meetings,veilhound_meeting_yields,veilhound_meeting_chases,veilhound_meeting_fights");
    // BONDS-CARRIER, saved with the world: transfers into a carrying Veilhound by a packmate at
    // the den (one per giver, carrier and tick) and the organic matter carriers received by them
    // (`FaunaLedger::carrier_feeds`, `carrier_fed_organic`).
    header.push_str(",veilhound_carrier_feeds,veilhound_carrier_fed_organic");
    // BELLWING-PIGMENT (2026-12-05): the mean amount of each nectar pigment over the living
    // bellwings at the sample, 0 to 1 (0 with none alive).
    for p in cubarium_voxel_fauna::pigment::Pigment::ALL {
        header.push_str(&format!(",pigment_{}_bellwing", p.name()));
    }
    census_plus_header(&mut header);
    header
}

/// CENSUS-PLUS (2026-12-10): the causes of every departure kind other than a kill (killers
/// are `kills_*_*`) and dispersal (`dispersed_*`), in [`Departure::ALL`] order.
fn census_plus_causes() -> impl Iterator<Item = Departure> {
    Departure::ALL.into_iter().filter(|d| !matches!(d, Departure::Killed { .. } | Departure::Dispersed))
}

/// CENSUS-PLUS (2026-12-10), last so no column before it moves. Per lineage:
/// - deaths by cause, cumulative with the world (`died_<cause>_<lineage>`: starved, drowned,
///   aged, removed (no corpse), desiccated, fell, groomed; `died_killed_` by any killer), and
///   the desiccated split: `died_thirst_` (a wild drinker's or a colonist's thirst) and
///   `died_dried_` (an amphibian dried out: desiccated less thirst);
/// - births, this process only (0 at a load): `born_` every paid newborn (live births,
///   hatchlings, fledglings, emerged larvae), `born_live_` the live births alone (hatchlings
///   are `eggs_hatched_`); and `young_` standing now, the bodies `query::stage_of` does not
///   call adult (riders, pups, juveniles);
/// - food swallowed, dry kg after any spill, this process only, by food class
///   (`ate_<food>_<lineage>`, [`Food::name`]: litter, cap_tissue, carrion, foliage, film,
///   nectar, fruit, larva), the leaf by host (`ate_leaf_stand_`, `ate_leaf_field_`: a
///   stand's foliage or a ground-cover field cell's; vines are eaten only by larvae and
///   rimlings, whose books are `larva_leaf_eaten` and `rimling_leaf_vine`), and the carrion
///   of live prey (`ate_kill_`: a killed or groomed body, or a rimling struck at a lure).
///
/// Then the world: the standing glowcap cap mass (`glowcap_caps_kg`, the glowcap stands'
/// foliage) and the bellwing nests' books, cumulative with the world (broods laid, eggs in
/// them, hatched, fledged).
fn census_plus_header(header: &mut String) {
    use cubarium_voxel_fauna::Food;
    for f in Founder::ALL {
        let n = f.name();
        for d in census_plus_causes() {
            header.push_str(&format!(",died_{}_{n}", d.name()));
        }
        header.push_str(&format!(",died_killed_{n},died_thirst_{n},died_dried_{n}"));
        header.push_str(&format!(",born_{n},born_live_{n},young_{n}"));
        for food in Food::ALL {
            header.push_str(&format!(",ate_{}_{n}", food.name()));
        }
        header.push_str(&format!(",ate_leaf_stand_{n},ate_leaf_field_{n},ate_kill_{n}"));
    }
    header.push_str(",glowcap_caps_kg,bellwing_broods,bellwing_nest_eggs,bellwing_nest_hatched,bellwing_fledged");
}

/// The [`census_plus_header`] cells.
fn census_plus_row(sim: &Sim, row: &mut Vec<String>) {
    use cubarium_observatory::query::{stage_of, LifeStage};
    use cubarium_voxel_fauna::Food;
    let fauna = sim.fauna();
    let a = fauna.view();
    let l = &a.ledger;
    let born = fauna.born_by_founder();
    let books = fauna.census_books();
    for f in Founder::ALL {
        let k = f.index();
        let causes = &l.deaths_by_founder_cause[k];
        for d in census_plus_causes() {
            row.push(causes[d.index()].to_string());
        }
        let killed: u64 = Founder::ALL.iter().map(|&by| causes[Departure::Killed { by }.index()]).sum();
        // A colonist's thirst is booked desiccated and not in the wild drinkers' books.
        let desiccated = causes[Departure::Desiccation.index()];
        let thirst = if f == Founder::Colonist { desiccated } else { l.thirst.deaths[k] };
        row.push(killed.to_string());
        row.push(thirst.to_string());
        row.push(desiccated.saturating_sub(thirst).to_string());
        row.push(born[k].to_string());
        row.push(books.live_born_by_founder[k].to_string());
        let young = a
            .animals
            .iter()
            .filter(|b| b.founder == Some(f) && stage_of(fauna.config(), b) != LifeStage::Adult)
            .count();
        row.push(young.to_string());
        for food in Food::ALL {
            row.push(format!("{:.6}", books.swallowed_by_founder_food[k][food.index()]));
        }
        for x in [books.leaf_swallowed_by_founder_host[k][0], books.leaf_swallowed_by_founder_host[k][1], books.kill_swallowed_by_founder[k]] {
            row.push(format!("{x:.6}"));
        }
    }
    let caps: f64 = sim.flora().view().stands.iter().filter(|s| s.species == Plant::Glowcap).map(|s| s.foliage).sum();
    row.push(format!("{caps:.6}"));
    let n = &l.nesting;
    row.extend([n.broods, n.eggs, n.hatched, n.fledged].map(|x| x.to_string()));
}

/// THIRST-A: straight-line proximity radius (m) and minimum free-water depth (m, 5 mm) for
/// `drinkers_near_water_4m`.
const WATER_NEAR_RADIUS_M: f64 = 4.0;
const WATER_NEAR_MIN_DEPTH_M: f64 = 0.005;

/// Share of springturf stands and field cover (in face-equivalents) that is cured (`None` if none).
fn springturf_cured_share(fv: &cubarium_voxel_flora::FloraView<'_>) -> Option<f64> {
    let mut total = 0.0;
    let mut cured = 0.0;
    for st in fv.stands.iter().filter(|st| st.species == Plant::Springturf) {
        total += 1.0;
        if st.cured {
            cured += 1.0;
        }
    }
    let t = fv.field.totals(Plant::Springturf);
    total += t.faces;
    cured += t.cured_faces;
    (total > 0.0).then(|| (cured / total).clamp(0.0, 1.0))
}

/// Whether `pose` lies within `radius_m` (3D straight-line Euclidean distance, wrap-aware on
/// `(x, z)`, vertical distance clamped to the free-water column `[floor_m, floor_m + depth_m]`)
/// of any support face carrying at least `min_depth_m` of free water.
fn body_near_free_water(
    view: &cubarium_voxel::VoxelView<'_>,
    pose: cubarium_voxel_fauna::Pose,
    radius_m: f64,
    min_depth_m: f64,
) -> bool {
    let c = view.config;
    let voxel_m = c.voxel_m;
    if !(voxel_m > 0.0) {
        return false;
    }
    let wrap = c.wrap();
    let wrap_m = c.wrap_m();
    let Some((ux, uz)) = wrap.col((pose.x / voxel_m).floor() as i64, (pose.z / voxel_m).floor() as i64) else {
        return false;
    };
    let r = (radius_m / voxel_m).ceil() as u32 + 1;
    let r2 = radius_m * radius_m;
    for z in wrap.z_span(uz, r).iter() {
        let cz = (f64::from(z) + 0.5) * voxel_m;
        for x in wrap.x_span(ux, r).iter() {
            let cx = (f64::from(x) + 0.5) * voxel_m;
            let xz2 = wrap_m.dist2((pose.x, pose.z), (cx, cz));
            if xz2 > r2 {
                continue;
            }
            for y in view.supports_in_column(i64::from(x), z) {
                let d = view.water_depth_m(i64::from(x), y, z);
                if d >= min_depth_m {
                    let floor_m = f64::from(y + 1) * voxel_m;
                    let wy = pose.y_m.clamp(floor_m, floor_m + d);
                    let dy = pose.y_m - wy;
                    if xz2 + dy * dy <= r2 {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn drinkers_near_water(
    view: &cubarium_voxel::VoxelView<'_>,
    fauna: &cubarium_voxel_fauna::FaunaView<'_>,
    radius_m: f64,
    min_depth_m: f64,
) -> usize {
    fauna
        .animals
        .iter()
        .filter(|an| {
            an.founder.is_some_and(|f| f != Founder::Colonist && fauna.config.founder(f).water_need_m3_per_day > 0.0)
                && body_near_free_water(view, an.pose, radius_m, min_depth_m)
        })
        .count()
}

/// SEED1-STUCK: how long a body must have pressed a refusing motor and stood still to count
/// in `pressed_stuck_*` (one sim minute). A readout's window, not a knob.
const STUCK_PRESSED_S: f64 = 60.0;

/// BLOOMCROWN-FRUIT: the stand species whose fruit the census lines out one by one.
const FRUIT_SPECIES: [Plant; 3] = [Plant::Bloomcrown, Plant::Lanternberry, Plant::Vaulttree];

/// One CSV row: `sim_min`, then per plant species the stand count, then per animal
/// species the animal count and mean body, then per lineage its count, mean body, eggs
/// and gestations, then the ledger counters, then the total litter.
fn print_row(
    minute: u64, sim: &Sim, tick_ms: f64, patch_min: usize, colony_run: &colony_manager::Driver,
    lj: &LjChain, laying: cubarium_voxel_fauna::larva::LayingSample,
) {
    println!("{}", row_cells(minute, sim, tick_ms, patch_min, colony_run, lj, laying).join(","));
}

fn row_cells(
    minute: u64, sim: &Sim, tick_ms: f64, patch_min: usize, colony_run: &colony_manager::Driver,
    lj: &LjChain, laying: cubarium_voxel_fauna::larva::LayingSample,
) -> Vec<String> {
    let f = sim.flora().view();
    let a = sim.fauna().view();

    let mut row = vec![minute.to_string()];
    for s in Plant::ALL {
        let n = f.stands.iter().filter(|st| st.species == s).count();
        row.push(n.to_string());
    }
    for s in Beast::ALL {
        let bodies: Vec<f64> = a
            .animals
            .iter()
            .filter(|an| an.species == s)
            .map(|an| an.body)
            .collect();
        row.push(bodies.len().to_string());
        let mean = if bodies.is_empty() {
            0.0
        } else {
            bodies.iter().sum::<f64>() / bodies.len() as f64
        };
        row.push(format!("{mean:.4}"));
    }
    for founder in Founder::ALL {
        let bodies: Vec<f64> = a
            .animals
            .iter()
            .filter(|an| an.founder == Some(founder))
            .map(|an| an.body)
            .collect();
        row.push(bodies.len().to_string());
        let mean = if bodies.is_empty() {
            0.0
        } else {
            bodies.iter().sum::<f64>() / bodies.len() as f64
        };
        row.push(format!("{mean:.4}"));
        row.push(a.eggs_by_founder(founder).to_string());
        row.push(a.gestating_by_founder(founder).to_string());
        row.push(a.ledger.dispersed_by_founder[founder.index()].to_string());
    }
    row.push(f.ledger.births.to_string());
    row.push(f.ledger.deaths.to_string());
    row.push(a.ledger.births.to_string());
    row.push(a.ledger.deaths.to_string());
    row.push(a.ledger.hatched.to_string());
    let litter: f64 = f.ground.iter().map(|g| g.litter).sum();
    row.push(format!("{litter:.4}"));
    let w = sim.world().view();
    row.push(format!("{:.4}", w.stored_m3()));
    row.push(format!("{:.4}", w.atmosphere_m3));
    row.push(w.ledger.rain_events.to_string());
    row.push(format!("{:.3e}", w.total_residual()));
    // Production and offtake, cumulative: consumed / fixed is the herbivores' share.
    row.push(format!("{:.4}", f.ledger.fixed_in));
    row.push(format!("{:.4}", f.ledger.consumed_organic_out));
    // Stands and the ground-cover field (GROUNDCOVER-1) together.
    let foliage: f64 = f.stands.iter().map(|st| st.foliage).sum::<f64>()
        + GC_SPECIES.iter().map(|&s| f.field.totals(s).foliage).sum::<f64>();
    row.push(format!("{foliage:.4}"));
    for s in Plant::ALL {
        let donor_min = f.config.species(s).donor_min;
        let n = f.stands.iter().filter(|st| st.species == s && st.wood >= donor_min).count();
        row.push(n.to_string());
    }
    let world = sim.world();
    let lake = cubarium_voxel::hydrate::lake(world);
    let level = if lake.surface_cells.is_empty() {
        f64::from(lake.level_y)
    } else {
        lake.surface_cells
            .iter()
            .map(|&i| f64::from(world.config().coords(i).1) + w.free[i])
            .sum::<f64>()
            / lake.surface_cells.len() as f64
    };
    row.push(format!("{level:.9}"));
    row.push(format!("{:.4}", lake.volume_m3));
    row.push(format!("{:.2}", lake.visible_m2));
    row.push(format!("{:.4}", world.pooled_m3()));
    row.push(format!("{:.4}", world.pore_m3()));
    row.push(format!("{:.4}", w.aquifer_m3));
    row.push(format!("{tick_ms:.3}"));
    let banked = f.ground.iter().filter(|g| !g.seeds.is_empty()).count();
    let c = world.config();
    let mut supports = 0usize;
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            supports += w.supports_in_column(x, z).len();
        }
    }
    let sprouting = f
        .ground
        .iter()
        .filter(|g| g.sprouting.is_some_and(|sp| g.seed_organic(sp) > 0.0))
        .count();
    row.push(banked.to_string());
    row.push(sprouting.to_string());
    row.push(supports.to_string());
    for founder in Founder::ALL {
        for cause in [Departure::Starved, Departure::Drowned] {
            row.push(a.ledger.departed_founder(founder, cause).to_string());
        }
    }
    for founder in Founder::ALL {
        let k = founder.index();
        let l = &a.ledger;
        for n in [
            l.wall_ascents_by_founder[k],
            l.wall_descents_by_founder[k],
            l.wall_ticks_by_founder[k],
            l.founder_ticks_by_founder[k],
            l.ledges_up_by_founder[k],
            l.ledges_down_by_founder[k],
        ] {
            row.push(n.to_string());
        }
    }
    let world = sim.world();
    let wx = world.weather();
    let c = wx.counts;
    row.push(format!("{:.3}", wx.temperature_c()));
    row.push(format!("{:.4}", world.rh()));
    row.push(format!("{:?}", wx.mode()));
    row.push(format!("{:.3}", wx.fog()));
    row.push(format!("{:.4}", world.view().ledger.rain_in));
    row.push(c.drizzles.to_string());
    row.push(c.showers.to_string());
    row.push(c.downpours.to_string());
    row.push(c.forced.to_string());
    row.push(c.gap_blocked.iter().sum::<u64>().to_string());
    row.push(c.strikes.to_string());
    row.push(format!("{:.4}", world.day_phase()));
    row.push(format!("{:.6}", wx.stream_m3_s()));
    row.push(format!("{:.4}", world.moisture()));
    for founder in Founder::ALL {
        let asleep = a
            .animals
            .iter()
            .filter(|an| {
                an.founder == Some(founder) && an.state == cubarium_voxel_fauna::State::Asleep
            })
            .count();
        row.push(asleep.to_string());
    }
    let l = a.ledger;
    for founder in Founder::ALL {
        let i = founder.index();
        let killed: u64 = Founder::ALL
            .iter()
            .map(|&by| l.departed_founder(founder, Departure::Killed { by }))
            .sum();
        let of = |p: &dyn Fn(&cubarium_voxel_fauna::Animal) -> bool| {
            a.animals
                .iter()
                .filter(|an| an.founder == Some(founder) && p(an))
                .count()
        };
        row.push(l.strikes_by_founder[i].to_string());
        row.push(l.hits_by_founder[i].to_string());
        row.push(l.dodges_by_founder[i].to_string());
        row.push(format!("{:.4}", l.healed_by_founder[i]));
        row.push(killed.to_string());
        // The minimal gut: fed (the eating latch off) where the satiated rest was.
        row.push(of(&|an| !an.eating).to_string());
        row.push(of(&|an| an.wound > 0.0).to_string());
        row.push(format!("{:.6}", l.eaten_carrion_by_founder[i]));
        row.push(l.eggs_laid_by_founder[i].to_string());
        row.push(l.eggs_hatched_by_founder[i].to_string());
    }
    {
        let bw = Founder::Bellwing.index();
        let struck = cubarium_voxel_fauna::perception::STRUCK;
        for by in [Founder::Chorister, Founder::Seedporter, Founder::Lanternjaw] {
            row.push(l.funnel[by.index()][bw][struck].to_string());
        }
        row.push(l.flushes_by_founder[bw].to_string());
        row.push(l.flush_escapes_by_founder[bw].to_string());
        let lj = Founder::Lanternjaw.index();
        row.push(l.counters_by_founder[lj].to_string());
        row.push(format!("{:.6}", l.counter_wound_by_founder[lj]));
    }
    for killer in Founder::ALL {
        for prey in Founder::ALL {
            row.push(
                l.departed_founder(prey, Departure::Killed { by: killer })
                    .to_string(),
            );
        }
    }
    // REMAINS: dead bodies hold their own carrion now; the column keeps counting it with the
    // ground's, as it did when a body lay in the ground pool.
    let carrion: f64 = f.ground.iter().map(|g| g.carrion).sum::<f64>() + a.remains.iter().map(|r| r.held.organic).sum::<f64>();
    let carcasses = a.remains.len();
    let dormant = a.clutches.iter().filter(|c| c.dormancy.is_some()).count();
    row.push(format!("{carrion:.6}"));
    row.push(carcasses.to_string());
    row.push(dormant.to_string());
    row.push(l.eggs_died.to_string());
    row.push(l.eggs_buried.to_string());
    let riders = a.animals.iter().filter(|b| b.attached.is_some()).count();
    row.push(riders.to_string());
    row.push(l.riders_attached.to_string());
    row.push(l.rider_dropoffs.to_string());
    row.push(l.riders_freed.to_string());
    {
        let t = sim.fauna().host_switches();
        row.push(t.tried.to_string());
        row.push(t.made.to_string());
        row.push(t.gave_up.to_string());
        row.push(sim.fauna().host_seekers().to_string());
    }
    {
        use cubarium_voxel_flora::SpurPhase;
        let faces = f.cover.faces();
        let phase = |p: SpurPhase| faces.iter().filter(|c| c.spur == p).count();
        let under = faces.iter().filter(|c| c.face.dir.is_underside()).count();
        row.push(f.cover.vines().len().to_string());
        row.push(faces.len().to_string());
        row.push((faces.len() - under).to_string());
        row.push(under.to_string());
        row.push(phase(SpurPhase::Bud).to_string());
        row.push(phase(SpurPhase::Flower).to_string());
        row.push(phase(SpurPhase::Fruit).to_string());
        row.push(format!("{:.6}", faces.iter().map(|c| c.nectar).sum::<f64>()));
        row.push(format!("{:.6}", faces.iter().map(|c| c.fruit).sum::<f64>()));
        let of = |sp: Plant| f.stands.iter().filter(move |s| s.species == sp);
        row.push(of(Plant::Bloomcrown).filter(|s| s.nectar > 0.0).count().to_string());
        row.push(format!("{:.6}", of(Plant::Bloomcrown).map(|s| s.nectar).sum::<f64>()));
        row.push(of(Plant::Lanternberry).filter(|s| s.fruit > 0.0).count().to_string());
        row.push(format!("{:.6}", of(Plant::Lanternberry).map(|s| s.fruit).sum::<f64>()));
        row.push(of(Plant::Lanternberry).filter(|s| s.crop.phase == cubarium_voxel_flora::CropPhase::Flower).count().to_string());
        let l = &f.ledger;
        row.push(l.flower_visits[0].to_string());
        row.push(l.flower_visits[1].to_string());
        row.push(l.crops_set[0].to_string());
        row.push(l.crops_set[1].to_string());
        row.push(format!("{:.6}", l.fruit_set[0]));
        row.push(format!("{:.6}", l.fruit_set[1]));
        row.push(format!("{:.6}", l.fruit_overhead));
        // The seedporter is the only fruit eater; its glide-and-perch bites book here.
        row.push(format!("{:.6}", a.ledger.fruit_eaten_by_source.iter().sum::<f64>()));
        row.extend(a.ledger.fruit_eaten_by_source.iter().map(|q| format!("{q:.6}")));
        row.extend(a.ledger.sips_by_kind.iter().map(|n| n.to_string()));
        {
            let open: std::collections::BTreeSet<cubarium_voxel_flora::Face> =
                faces.iter().filter(|c| c.spur == SpurPhase::Flower).map(|c| f.cover.bloom_of(c.face)).collect();
            row.push(open.len().to_string());
        }
        row.push(format!("{:.6}", of(Plant::Vaulttree).map(|s| s.fruit).sum::<f64>()));
        row.push(format!("{:.6}", l.fruit_fell[Plant::Vaulttree.index()]));
        row.push(format!("{:.6}", a.ledger.fruit_eaten_by_plant[Plant::Vaulttree.index()]));
        let t = sim.fauna().check_tally();
        for n in [t.walks, t.switches, t.visits, t.checks, t.found, t.checkers, t.give_ups] {
            row.push(n.to_string());
        }
        row.push(a.ledger.climbs.to_string());
        let fa = sim.fauna();
        let oldest = a
            .animals
            .iter()
            .filter(|b| fa.steer_of(b.id) == Some(cubarium_voxel_fauna::Steer::Check))
            .filter_map(|b| fa.tree_checks_of(b.id).filter(|m| m.aim.is_some()).map(|m| fa.tick().saturating_sub(m.aim_since)))
            .max()
            .unwrap_or(0);
        row.push(format!("{:.1}", oldest as f64 / f64::from(cubarium_voxel_fauna::TICK_HZ)));
    }
    let edible: f64 = f.stands.iter().flat_map(|s| f.layers(s)).map(|l| l.edible()).sum();
    row.push(format!("{edible:.6}"));
    for s in CONTEST_SPECIES {
        for c in cubarium_voxel_flora::DeathCause::ALL {
            row.push(f.ledger.deaths_by_cause[c.index()][s.index()].to_string());
        }
    }
    for s in CONTEST_SPECIES {
        let k = s.index();
        let l = f.ledger;
        let under = f.stands.iter().filter(|st| st.species == s && st.place == cubarium_voxel_flora::FaceLayer::Under).count();
        row.push(under.to_string());
        row.push(l.recruits[k].to_string());
        row.push(l.escapes[k].to_string());
        row.push(l.under_deaths[cubarium_voxel_flora::DeathCause::Starved.index()][k].to_string());
        row.push(l.under_deaths.iter().map(|c| c[k]).sum::<u64>().to_string());
    }
    {
        let k = Plant::Springturf.index();
        row.push(f.stands.iter().filter(|st| st.species == Plant::Springturf && st.cured).count().to_string());
        row.push(f.ledger.cures[k].to_string());
        row.push(f.ledger.cure_wakes[k].to_string());
    }
    {
        use cubarium::voxel::patches;
        let view = sim.world().view();
        let (drained, drained_water) = patches::drained_ground_water(&view, f.config);
        row.push(drained.to_string());
        for (s, _) in PATCH_SPECIES {
            let mut held = patches::held_faces(f.stands, s);
            // The field's faces holding the species (GROUNDCOVER-2, plan 3.4).
            held.extend(
                f.field
                    .cells()
                    .iter()
                    .filter(|c| c.stock(s).is_some_and(|st| st.cover >= FIELD_PATCH_COVER_MIN))
                    .map(|c| c.site),
            );
            let p = patches::patches(&held, view.config.width, patch_min);
            row.push(p.largest.to_string());
            row.push(format!("{:.4}", p.largest as f64 / drained.max(1) as f64));
            row.push(p.at_least.to_string());
        }
        // The dry season (DRY-SEASON): whether it holds now, and the drained ground's
        // mean root water on the available-water scale.
        row.push(u8::from(sim.world().in_dry_season()).to_string());
        row.push(format!("{drained_water:.4}"));
    }
    {
        use cubarium::voxel::patches;
        let c = sim.world().config();
        row.push(format!("{:.6}", f64::from(c.width) * f64::from(c.depth) * c.voxel_m.powi(2)));
        row.push(c.voxel_m.to_string());
        let mut held = patches::held_faces(f.stands, Plant::Vaulttree);
        held.sort_unstable();
        held.dedup();
        let floor: std::collections::HashSet<_> = held.iter().map(|s| (s.x, s.z)).collect();
        row.push(floor.len().to_string());
        // Reuse the world's wrap-aware connectivity and the census patch stair rule.
        let faces: Vec<_> = held.iter().map(|s| (s.x, s.y, s.z)).collect();
        let groups = cubarium_voxel::walk::components(&faces, c.width, patches::STEP_MAX);
        let mut sizes = vec![0usize; held.len()];
        for group in groups {
            sizes[group] += 1;
        }
        sizes.sort_unstable_by(|a, b| b.cmp(a));
        row.push(sizes.get(1).copied().unwrap_or(0).to_string());
        // Stand.light is canopy/terrain exposure, without the day/night multiplier:
        // night cannot make an exposed colony qualify as dark habitat.
        let caps: Vec<_> = f.stands.iter().filter(|s| s.species == Plant::Glowcap).collect();
        let lit = caps.iter().filter(|s| s.light > f.config.founder_log_shade_max).count();
        row.push(format!("{:.6}", lit as f64 / caps.len().max(1) as f64));
        let l = &f.ledger;
        let all = cubarium_voxel_sim::pyramid::all_leaf;
        row.push(format!("{:.6}", all(&l.foliage_built, l.vine_foliage_built, f.config)));
        row.push(format!("{:.6}", all(&l.foliage_taken, l.vine_foliage_taken, f.config)));
        row.push(format!("{:.6}", l.vine_foliage_built));
        row.push(format!("{:.6}", l.vine_foliage_taken));
    }
    {
        use cubarium_voxel_fauna::pods::*;
        let av = sim.fauna().view();
        let stock = av.rimling_stocks();
        let flying: u64 = av.pods.pods().iter().filter(|p| matches!(p.state, PodState::Flying { .. }))
            .map(|p| u64::from(p.count)).sum();
        let b = &av.ledger.rimling;
        let leaf = |i: usize| b.young_leaf[i] + b.adult_leaf[i];
        let classes = [leaf(HOST_STAND), leaf(HOST_VINE), leaf(HOST_FIELD)];
        row.extend([
            stock.eggs.to_string(), format!("{:.3}", stock.young),
            (stock.adults - flying).to_string(), flying.to_string(),
            format!("{:.0}", b.adults_emerged.heads), format!("{:.6}", b.adults_emerged.organic),
            format!("{:.6}", classes.iter().sum::<f64>()),
        ]);
        row.extend(classes.map(|kg| format!("{kg:.6}")));
        for flow in [
            b.young_caught[CAUGHT_SEEDPORTER], b.young_caught[CAUGHT_COLONY],
            b.young_caught[CAUGHT_BROWSER], b.adults_caught[CAUGHT_HUNTER], b.adults_caught[CAUGHT_LURE],
        ] {
            row.extend([format!("{:.3}", flow.heads), format!("{:.6}", flow.organic)]);
        }
        let birds = cubarium_voxel_fauna::skewgaze::census(sim.fauna());
        let l = &av.ledger.skewgaze;
        row.extend([
            birds.pairs.to_string(), birds.grounds.to_string(), birds.nests.to_string(),
            birds.chicks.to_string(), l.deliveries.to_string(), format!("{:.6}", l.delivered_organic),
        ]);
    }
    {
        let av = sim.fauna().view();
        let fv = sim.flora().view();
        let wv = sim.world().view();
        for founder in drinking_lineages(av.config) {
            let k = founder.index();
            row.push(format!("{:.6}", av.ledger.thirst.food_water_m3[k]));
            row.push(format!("{:.6}", av.ledger.thirst.drunk_m3[k]));
            row.push(av.ledger.thirst.deaths[k].to_string());
            let (mut n_alive, mut sum_days, mut max_days, mut latched) = (0usize, 0.0f64, 0.0f64, 0usize);
            for an in av.animals.iter().filter(|an| an.founder == Some(founder)) {
                let d = cubarium_voxel_fauna::wild_thirst::days(av.config, an);
                n_alive += 1;
                sum_days += d;
                max_days = max_days.max(d);
                latched += usize::from(an.drinking);
            }
            if n_alive > 0 {
                row.push(format!("{:.4}", sum_days / n_alive as f64));
                row.push(format!("{max_days:.4}"));
            } else {
                row.push(String::new());
                row.push(String::new());
            }
            row.push(latched.to_string());
            row.push(format!("{:.6}", av.ledger.cured_leaf_eaten_by_founder[k]));
        }
        row.push(match springturf_cured_share(&fv) {
            Some(share) => format!("{share:.4}"),
            None => String::new(),
        });
        row.push(drinkers_near_water(&wv, &av, WATER_NEAR_RADIUS_M, WATER_NEAR_MIN_DEPTH_M).to_string());
    }
    {
        let l = &sim.fauna().view().ledger;
        row.push(l.hound_tests.to_string());
        row.push(l.hound_test_commits.to_string());
        row.push(l.hound_give_ups.to_string());
        row.push(l.kicks_landed_by_founder[Founder::Loftstrider.index()].to_string());
        row.push(l.kick_backs.to_string());
        row.push(l.pack_hunts_by_prey[Founder::Loftstrider.index()].to_string());
        row.push(l.pack_standoffs_by_prey[Founder::Loftstrider.index()].to_string());
        row.push(l.kicks_at_hunters_by_founder[Founder::Loftstrider.index()].to_string());
        row.push(l.carrion_trail_samples.to_string());
        row.push(l.carrion_trail_finds.to_string());
        row.push(l.carrion_trail_give_ups.to_string());
    }
    {
        let av = sim.fauna().view();
        let (vine, tree) = av.larvae.count_by_kind();
        let l = &av.ledger.larva;
        row.push(format!("{vine:.3}"));
        row.push(format!("{tree:.3}"));
        row.push(format!("{:.6}", av.larvae.organic()));
        row.push(l.eggs_laid.to_string());
        row.push(l.emerged.to_string());
        row.push(format!("{:.3}", l.died_background));
        row.push(format!("{:.3}", l.eaten_seedporter));
        row.push(format!("{:.6}", l.eaten_seedporter_out.organic));
        row.push(format!("{:.3}", l.eaten_browser));
        row.push(format!("{:.6}", l.leaf_in.organic));
        row.push(format!("{:.3}", l.died_host));
        row.push(format!("{:.3}", l.died_starved));
        row.push(format!("{:.3}", av.larvae.pool_count()));
        row.push(format!("{:.3}", l.eaten_crown));
        row.push(format!("{:.3}", l.eaten_crown_fullness));
        row.push(format!("{:.3}", l.eaten_thin));
        use cubarium_voxel_fauna::larva::{LarvaHost, laying_crown_band};

        let (mut n_crown, mut f_sum, mut n_all, mut c_sum) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        let (mut hosts, mut short, mut max_count) = (0usize, 0usize, 0.0f64);
        for (k, h) in av.larvae.hosts() {
            let n = h.count();
            let cover = sim.fauna().config().founder(h.lineage).larva.map_or(0.0, |t| cubarium_voxel_fauna::larva::cover(&t, h.crown_fullness));
            n_all += n;
            c_sum += n * cover;
            if matches!(k, LarvaHost::Stand(_)) && n > 0.0 {
                n_crown += n;
                f_sum += n * h.crown_fullness;
                hosts += 1;
                max_count = max_count.max(n);
                short += usize::from(h.cohorts.iter().any(|c| c.unfed_s > 0.0));
            }
        }
        row.push(if n_crown > 0.0 { format!("{:.4}", f_sum / n_crown) } else { String::new() });
        row.push(if n_all > 0.0 { format!("{:.4}", c_sum / n_all) } else { String::new() });
        let bw = av.config.founder(Founder::Bellwing);
        let v = sim.world().config().voxel_m;
        let empty = bw.flight.zip(bw.larva).map_or(0, |(flight, larva)| {
            if !(larva.vaulttree_share > 0.0) {
                return 0;
            }
            f.stands.iter().filter(|s| {
                laying_crown_band(&f, s, v, flight.band_max_m).is_some()
                    && av.larvae.host(LarvaHost::Stand(s.id)).is_none_or(|h| h.count() <= 0.0)
            }).count()
        });
        row.push(hosts.to_string());
        row.push(if hosts > 0 { format!("{:.3}", n_crown / hosts as f64) } else { String::new() });
        row.push(format!("{max_count:.3}"));
        row.push(short.to_string());
        row.push(empty.to_string());
        row.push(if laying.clutches > 0 { format!("{:.3}", laying.distance_m / laying.clutches as f64) } else { String::new() });
        row.push(laying.held.to_string());
        row.push(laying.fed_first.to_string());
    }
    {
        let fa = sim.fauna();
        let av = fa.view();
        let ls = Founder::Loftstrider;
        let ring = f64::from(sim.world().config().width) * sim.world().config().voxel_m;
        let far_m = fa.config().founder(ls).young.excursion_m;
        let (mut calves, mut far, mut orphan, mut dist) = (0usize, 0usize, 0usize, 0.0f64);
        for a in av.animals.iter().filter(|a| a.founder == Some(ls) && cubarium_voxel_fauna::roam::young_of_mother(fa.config(), a)) {
            calves += 1;
            match cubarium_voxel_fauna::mother_body(a).and_then(|m| av.animal(m)) {
                Some(m) => {
                    let dx = (a.pose.x - m.pose.x).rem_euclid(ring);
                    let d = dx.min(ring - dx).hypot(a.pose.z - m.pose.z);
                    dist += d;
                    far += usize::from(d > far_m);
                }
                None => orphan += 1,
            }
        }
        let with_mother = calves - orphan;
        let t = fa.roam_tally(ls);
        row.push(calves.to_string());
        row.push(far.to_string());
        row.push(orphan.to_string());
        row.push(if with_mother > 0 { format!("{:.2}", dist / with_mother as f64) } else { String::new() });
        row.push(t.started.iter().sum::<u64>().to_string());
        row.push(t.bleats.to_string());
        let h = fa.harm_tally();
        for f in Founder::ALL {
            row.push(h.young_wounds[f.index()][ls.index()].to_string());
            row.push(h.young_kills[f.index()][ls.index()].to_string());
        }
        for f in Founder::ALL {
            row.push(h.wounds[f.index()][ls.index()].to_string());
            row.push(h.wounds[f.index()][Founder::Chorister.index()].to_string());
        }
        // CALF-ROAM: the farthest calf, the calves out of sight, the excursions' ends, and the
        // sleepers' distance to a den.
        let sight_m = fa.config().founder(ls).senses.sight_m;
        let ground = |ax: f64, az: f64, bx: f64, bz: f64| {
            let dx = (ax - bx).rem_euclid(ring);
            dx.min(ring - dx).hypot(az - bz)
        };
        let (mut max_m, mut unseen) = (0.0f64, 0usize);
        for a in av.animals.iter().filter(|a| a.founder == Some(ls) && cubarium_voxel_fauna::roam::young_of_mother(fa.config(), a)) {
            if let Some(m) = cubarium_voxel_fauna::mother_body(a).and_then(|m| av.animal(m)) {
                let d = ground(a.pose.x, a.pose.z, m.pose.x, m.pose.z);
                max_m = max_m.max(d);
                unseen += usize::from(d > sight_m);
            }
        }
        row.push(if with_mother > 0 { format!("{max_m:.2}") } else { String::new() });
        row.push(unseen.to_string());
        for e in cubarium_voxel_fauna::roam::End::ALL {
            row.push(t.ended[e.index()].to_string());
        }
        let voxel_m = sim.world().config().voxel_m;
        let dens: Vec<(f64, f64)> = fa
            .animals()
            .iter()
            .filter(|a| a.founder == Some(Founder::Chorister))
            .filter_map(|a| fa.den_of(a.id))
            .map(|den| ((f64::from(den.x) + 0.5) * voxel_m, (f64::from(den.z) + 0.5) * voxel_m))
            .collect();
        let (mut asleep, mut den_sum, mut den_min) = (0usize, 0.0f64, f64::INFINITY);
        for a in av.animals.iter().filter(|a| {
            a.founder == Some(ls) && a.state == cubarium_voxel_fauna::State::Asleep && !cubarium_voxel_fauna::roam::young_of_mother(fa.config(), a)
        }) {
            asleep += 1;
            if let Some(d) = dens.iter().map(|&(x, z)| ground(a.pose.x, a.pose.z, x, z)).min_by(f64::total_cmp) {
                den_sum += d;
                den_min = den_min.min(d);
            }
        }
        row.push(asleep.to_string());
        let slept_by_den = asleep > 0 && !dens.is_empty();
        row.push(if slept_by_den { format!("{:.2}", den_sum / asleep as f64) } else { String::new() });
        row.push(if slept_by_den { format!("{den_min:.2}") } else { String::new() });
    }
    for k in Founder::ALL {
        row.push(format!("{:.6e}", a.ledger.n_absorbed_by_founder[k.index()]));
        row.push(format!("{:.6e}", a.ledger.n_built_by_founder[k.index()]));
    }
    // COLONY C4/C6: the colony columns (header comment).
    {
        let fa = sim.fauna();
        let av = fa.view();
        let fv = sim.flora().view();
        let c = cubarium_voxel_fauna::colony::census(fa, &fv);
        let l = &av.ledger.colony;
        let col = Founder::Colony;
        row.push(c.colonies.to_string());
        row.push(c.on_trees.to_string());
        row.push(c.on_vines.to_string());
        row.push(format!("{:.1}", c.workers));
        row.push(format!("{:.6e}", c.body));
        row.push(format!("{:.6e}", c.brood));
        row.push(format!("{:.6e}", c.pool));
        row.push(format!("{:.3}", l.kills));
        row.push(format!("{:.6e}", l.kills_organic));
        row.push(format!("{:.3}", l.kills_home));
        row.push(format!("{:.3}", l.kills_reach));
        row.push(format!("{:.3}", l.kills_tree));
        row.push(format!("{:.3}", l.kills_vine));
        row.push(format!("{:.6e}", l.sap_in.organic));
        row.push(format!("{:.6e}", l.fruit_in.organic));
        row.push(format!("{:.6e}", l.turnover_out.organic));
        row.push(format!("{:.6e}", l.defend_out.organic));
        row.push(l.buds.to_string());
        row.push(l.absconds.to_string());
        row.push(av.ledger.departed_founder(col, cubarium_voxel_fauna::Departure::Starved).to_string());
        row.push(av.ledger.departed_founder(col, cubarium_voxel_fauna::Departure::Aged).to_string());
        row.push(l.died_host_lost.to_string());
        row.push(c.crowned.to_string());
        row.push(c.crowned_guarded.to_string());
        row.push(c.big_vines.to_string());
        row.push(c.big_vines_guarded.to_string());
        row.push(if c.crowned > 0 { format!("{:.3}", c.crowned_guarded as f64 / c.crowned as f64) } else { String::new() });
        row.push(c.defending.to_string());
        row.push(l.bites_deterred.to_string());
        row.push(format!("{:.3}", av.ledger.larva.eaten_colony));
        row.push(format!("{:.6e}", av.ledger.larva.eaten_colony_out.organic));
        let ls = &av.ledger.foliage_bites_by_founder_plant[Founder::Loftstrider.index()];
        for p in [Plant::Vaulttree, Plant::Umbrellafrond, Plant::Lanternberry] {
            row.push(ls[p.index()].to_string());
        }
        for n in l.held_samples {
            row.push(n.to_string());
        }
        let r = cubarium_voxel_fauna::colony::reach_census(fa, &fv, sim.world().config());
        let all = r.in_tree + r.out_tree + r.in_vine + r.out_vine;
        for x in [r.in_tree, r.out_tree, r.in_vine, r.out_vine] {
            row.push(format!("{x:.2}"));
        }
        row.push(if all > 0.0 { format!("{:.3}", (r.out_tree + r.out_vine) / all) } else { String::new() });
        row.push(format!("{:.2}", r.big_m2));
        row.push(format!("{:.2}", r.mean_crown_m2));
        for x in r.vine_top_m2 {
            row.push(format!("{x:.2}"));
        }
        row.push(r.vines_ge_20.to_string());
        row.push(r.vines_ge_half_crown.to_string());
        row.push(r.big_covered.to_string());
        row.push(r.big_uncovered.to_string());
        for line in r.whatif {
            for x in line {
                row.push(if x.is_finite() { format!("{x:.3}") } else { String::new() });
            }
        }
    }
    {
        let field = f.field;
        let stand_gc: f64 = f.stands.iter().filter(|st| GC_SPECIES.contains(&st.species)).map(|st| st.foliage).sum();
        let field_gc: f64 = GC_SPECIES.iter().map(|&s| field.totals(s).foliage).sum();
        row.push(format!("{:.4}", stand_gc + field_gc));
        let face_m2 = sim.world().config().cell_area();
        for s in GC_SPECIES {
            let t = field.totals(s);
            row.push(format!("{:.3}", t.faces));
            row.push(format!("{:.4}", t.faces * face_m2));
            row.push(format!("{:.4}", t.foliage));
            row.push(format!("{:.3}", t.cured_faces));
        }
        row.push(field.cells().len().to_string());
        let r = staged::Residuals::of(sim.world(), sim.flora(), sim.fauna());
        for v in r.flora {
            row.push(format!("{v:.3e}"));
        }
        for s in GC_SPECIES {
            let k = s.index();
            let l = f.ledger;
            row.push(format!("{:.3}", l.cover_runner[k]));
            row.push(format!("{:.3}", l.cover_seeded[k]));
            row.push(format!("{:.3}", l.cover_lost.iter().map(|c| c[k]).sum::<f64>()));
            let seed: f64 = field.seeds().iter().filter(|d| d.species == s).map(|d| d.organic).sum();
            row.push(format!("{seed:.4}"));
        }
        for s in GC_SPECIES {
            row.push(format!("{:.4}", f.ledger.foliage_taken[s.index()]));
            row.push(a.ledger.bites_by_plant[s.index()].to_string());
        }
        let stripped = field
            .cells()
            .iter()
            .filter(|c| cubarium_voxel_flora::GroundCover::shown_of(f.config, c).is_some_and(|sh| !sh.foliage))
            .count();
        let (mut d, mut n) = (0.0f64, 0usize);
        for st in field.cells().iter().flat_map(|c| c.stocks.iter()) {
            d += st.defence;
            n += 1;
        }
        row.push(stripped.to_string());
        row.push(if n > 0 { format!("{:.4}", d / n as f64) } else { String::new() });
    }
    {
        let view = sim.world().view();
        let vc = &f.config.latticevine;
        let (mut wet, mut dry, mut sat, mut sum, mut n) = (0usize, 0usize, 0usize, 0.0f64, 0usize);
        for cf in f.cover.iter() {
            let w = cubarium_voxel_flora::Cover::wall_water(&view, cf.face);
            wet += usize::from(w >= vc.wet_water);
            dry += usize::from(w < vc.dry_water);
            let (x, y, z) = (cf.face.x, cf.face.y, cf.face.z);
            sat += usize::from(view.pore_at(x as i64, y, z) >= 1.0 - 1e-9);
            sum += w;
            n += 1;
        }
        row.push(f.cover.vines().iter().filter(|v| v.dormant).count().to_string());
        row.push(wet.to_string());
        row.push(dry.to_string());
        row.push(sat.to_string());
        row.push(if n > 0 { format!("{:.4}", sum / n as f64) } else { String::new() });
        let (root, seep) = f.cover.session_drink_m3();
        row.push(format!("{root:.6}"));
        row.push(format!("{seep:.6}"));
        row.push(f.ground.iter().filter(|g| g.film > 0.0).count().to_string());
        row.push(format!("{:.4}", f.ground.iter().map(|g| g.film).sum::<f64>()));
        row.push(format!("{:.3e}", view.ledger.transpiration_out - f.ledger.transpired_m3));
        wall_map(&view, f.cover, vc, &mut row);
    }
    {
        let world = sim.world();
        let v = world.view();
        let l = v.ledger;
        row.push(format!("{:.4}", world.cloud_m3()));
        row.push(format!("{:.4}", world.reservoir_m3()));
        row.push(format!("{:.4}", world.sky_rh()));
        row.push(format!("{:.3}", v.weather.cloud_cover));
        row.push(format!("{:.3}", world.weather().season_c()));
        row.push(format!("{:?}", world.weather().cloud_mode()));
        row.push(format!("{:.3e}", world.weather().cloud_rain_m_s()));
        for x in [
            l.evaporation_out,
            l.transpiration_out,
            l.outlet_out,
            l.atmosphere_out,
            l.cloud_rain,
            l.condensed,
            l.cloud_evaporated,
            l.core_seep,
            l.core_pumped,
            l.soil_evaporation_out,
            l.core_drawn,
            l.core_returned,
        ] {
            row.push(format!("{x:.4}"));
        }
    }
    for sp in FRUIT_SPECIES {
        let k = sp.index();
        let l = &f.ledger;
        row.push(l.crops_set_by[k][0].to_string());
        row.push(l.crops_set_by[k][1].to_string());
        for x in [l.fruit_set_by[k][0] + l.fruit_set_by[k][1], l.fruit_made[k], l.fruit_fell[k], l.fruit_sown[k], a.ledger.fruit_eaten_by_plant[k]] {
            row.push(format!("{x:.6}"));
        }
        let of = || f.stands.iter().filter(move |s| s.species == sp);
        row.push(format!("{:.6}", of().map(|s| s.fruit).sum::<f64>()));
        row.push(of().filter(|s| s.crop.phase == cubarium_voxel_flora::CropPhase::Flower).count().to_string());
    }
    // Read the kept world's seed, including fallback and loaded-world starts.
    row.push(sim.world().config().seed.to_string());
    row.extend(colony_run.row(sim));
    row.extend(sim.fauna().stuck_by_founder(STUCK_PRESSED_S).iter().map(|n| n.to_string()));
    row.push(format!("{:.9}", w.total_water_m3()));
    row.push(format!("{:.9e}", w.water_residual()));
    row.extend([
        format!("{:.9}", world.aquifer_head_m()),
        format!("{:.9}", w.ledger.expected_total()),
        format!("{:.9e}", w.atmosphere_residual()),
        format!("{:.9e}", w.cloud_residual()),
        format!("{:.9e}", w.reservoir_residual()),
        format!("{:.9}", w.cloud_m3),
        format!("{:.9}", w.reservoir_m3),
        format!("\"{}\"", serde_json::to_string(w.ledger).expect("water ledger").replace('"', "\"\"")),
    ]);
    row.push(lj.hatched_laid.to_string());
    row.push(lj.hatched_founding.to_string());
    row.push(lj.laid_recruits().to_string());
    {
        let q = sim.fauna().hatch_quests();
        row.push(q.set_out.to_string());
        row.push(q.hosted.to_string());
        row.push(q.gave_up.to_string());
        row.push(sim.fauna().hatch_seekers().to_string());
    }
    row.extend(lj.hostless().iter().map(|n| n.to_string()));
    {
        use cubarium_voxel_fauna::arrival::ArrivalState;
        let roster = sim.fauna().arrivals();
        for f in Founder::ALL {
            let r = roster.of(f);
            row.push(match r.state {
                ArrivalState::Off => "off",
                ArrivalState::Pending => "pending",
                ArrivalState::Arrived => "arrived",
            }.to_string());
            row.push(roster.arrival_minute(f).map_or("nan".to_string(), |m| format!("{m:.2}")));
            row.push(r.arrived_bodies.to_string());
            let checked = r.checked_s.is_some();
            row.push(if checked { format!("{:.3}", r.supply_kg_yr) } else { "nan".to_string() });
            row.push(if checked { format!("{:.3}", r.need_kg_yr) } else { "nan".to_string() });
        }
    }
    let groups = cubarium_voxel_fauna::social::groups(sim.fauna());
    row.extend([groups.groups.len(), groups.pairs(), groups.loners.len(), groups.strays.len()].map(|n| n.to_string()));
    row.push(groups.groups.iter().map(|g| format!("{}:{}", g.label, g.dependants.len())).collect::<Vec<_>>().join(";"));
    let l = &sim.fauna().view().ledger;
    row.extend([l.meetings, l.meeting_yields, l.meeting_chases, l.meeting_fights].map(|n| n.to_string()));
    row.push(l.carrier_feeds.to_string());
    row.push(format!("{:.6}", l.carrier_fed_organic));
    {
        let (mean, _) = cubarium_voxel_fauna::pigment::mean_of(a.animals.iter(), Founder::Bellwing);
        row.extend(mean.iter().map(|m| format!("{m:.4}")));
    }
    census_plus_row(sim, &mut row);
    row
}

/// The wet-cliff map's height bands over the water table, by their low edge in metres.
const WALL_BANDS: [&str; 5] = ["h0", "h05", "h1", "h2", "h4"];
const WALL_BAND_LO: [f64; 5] = [0.0, 0.5, 1.0, 2.0, 4.0];
/// The spring's neighbourhood for the map, metres.
const WALL_SPRING_M: f64 = 3.0;

/// One rock wall cell of the map: its index, height band, near the spring, roofed.
#[derive(Clone, Copy)]
struct WallCell {
    i: u32,
    band: u8,
    spring: bool,
    roofed: bool,
}

thread_local! {
    /// The wall cells, for the terrain version and table row they were read at.
    static WALLS: std::cell::RefCell<(Option<(u64, u32)>, Vec<WallCell>)> = const { std::cell::RefCell::new((None, Vec::new())) };
}

/// The census's wet-cliff columns ([`print_header`]): rock wall cells above the water table
/// by class, their mean available water and the vine faces on them.
fn wall_map(
    view: &cubarium_voxel::VoxelView<'_>,
    cover: &cubarium_voxel_flora::Cover,
    vc: &cubarium_voxel_flora::VineConfig,
    row: &mut Vec<String>,
) {
    let c = view.config;
    let head = c.aquifer_head_m(view.aquifer_m3);
    let head_row = (head / c.voxel_m).floor() as u32;
    let plane = c.width as usize * c.depth as usize;
    // The available water a seep-drinking face reads (`Cover::wall_water`): 0 at rock's
    // wilting point, 1 at its field capacity; capped at 1 here.
    let (wp, fc) = (
        c.materials.wilting_point(cubarium_voxel::Material::Rock),
        c.materials.field_capacity(cubarium_voxel::Material::Rock),
    );
    let aw_of = |i: usize| {
        if fc <= wp { 0.0 } else { ((view.pore(i) - wp) / (fc - wp)).clamp(0.0, 1.0) }
    };
    WALLS.with(|cell| {
        let mut cell = cell.borrow_mut();
        let key = (view.terrain_version, head_row);
        if cell.0 != Some(key) {
            let mut walls = Vec::new();
            for i in 0..view.material.len() {
                if view.material[i] != cubarium_voxel::Material::Rock {
                    continue;
                }
                let (x, y, z) = c.coords(i);
                let h = (f64::from(y) + 0.5) * c.voxel_m - head;
                if h < 0.0 {
                    continue;
                }
                let open = |j: usize| !view.material[j].is_solid();
                let wall = open(c.index(i64::from(x) - 1, y, z))
                    || open(c.index(i64::from(x) + 1, y, z))
                    || (z > 0 && open(c.index(i64::from(x), y, z - 1)))
                    || (z + 1 < c.depth && open(c.index(i64::from(x), y, z + 1)));
                if !wall {
                    continue;
                }
                let band = WALL_BAND_LO.iter().rposition(|&lo| h >= lo).unwrap_or(0) as u8;
                let spring = view.spring.is_some_and(|(sx, sy, sz)| {
                    let d = (i64::from(x) - i64::from(sx)).rem_euclid(i64::from(c.width));
                    let dx = d.min(i64::from(c.width) - d) as f64;
                    let (dy, dz) = (f64::from(y) - f64::from(sy), f64::from(z) - f64::from(sz));
                    (dx * dx + dy * dy + dz * dz).sqrt() * c.voxel_m <= WALL_SPRING_M
                });
                let col = i % plane;
                let mut roofed = false;
                let mut gap = false;
                for yy in y + 1..c.height {
                    let solid = view.material[yy as usize * plane + col].is_solid();
                    if !solid {
                        gap = true;
                    } else if gap {
                        roofed = true;
                        break;
                    }
                }
                walls.push(WallCell { i: i as u32, band, spring, roofed });
            }
            *cell = (Some(key), walls);
        }
        let walls = &cell.1;
        // Per class: (sum of aw, cells, vine faces); classes 0..5 bands, 5 spring, 6 roofed.
        let mut acc = [(0.0f64, 0usize, 0usize); 7];
        let (mut wet, mut dry) = (0usize, 0usize);
        let mut class_of: rustc_hash::FxHashMap<u32, (u8, bool, bool)> = rustc_hash::FxHashMap::default();
        class_of.reserve(walls.len());
        for w in walls {
            let aw = aw_of(w.i as usize);
            wet += usize::from(aw >= vc.wet_water);
            dry += usize::from(aw < vc.dry_water);
            let mut add = |k: usize| {
                acc[k].0 += aw;
                acc[k].1 += 1;
            };
            add(w.band as usize);
            if w.spring {
                add(5);
            }
            if w.roofed {
                add(6);
            }
            class_of.insert(w.i, (w.band, w.spring, w.roofed));
        }
        for cf in cover.iter() {
            let (x, y, z) = (cf.face.x, cf.face.y, cf.face.z);
            if x >= c.width || y >= c.height || z >= c.depth {
                continue;
            }
            if let Some(&(band, spring, roofed)) = class_of.get(&(c.index(i64::from(x), y, z) as u32)) {
                acc[band as usize].2 += 1;
                if spring {
                    acc[5].2 += 1;
                }
                if roofed {
                    acc[6].2 += 1;
                }
            }
        }
        for (sum, n, faces) in acc {
            row.push(if n > 0 { format!("{:.4}", sum / n as f64) } else { String::new() });
            row.push(faces.to_string());
        }
        row.push(walls.len().to_string());
        row.push(wet.to_string());
        row.push(dry.to_string());
    });
}

/// `DEATHLOG=path` / `STANDLOG=path` (env): diagnosis of plant deaths. Every stand that
/// disappears, with its last state; and per minute per species the stands' reserve and
/// foliage against their caps.
struct DeathLog {
    out: Option<std::io::BufWriter<std::fs::File>>,
    stands_out: Option<std::io::BufWriter<std::fs::File>>,
    last: std::collections::HashMap<u64, (cubarium_voxel_flora::Stand, u64)>,
}

impl DeathLog {
    fn new(sim: &Sim) -> DeathLog {
        use std::io::Write;
        let open = |var: &str, header: &str| {
            std::env::var(var).ok().map(|p| {
                let mut f = std::io::BufWriter::new(std::fs::File::create(p).expect("log"));
                writeln!(f, "{header}").unwrap();
                f
            })
        };
        let out = open(
            "DEATHLOG",
            "tick,day_phase,daylight,species,age_s,wood,alive_min,foliage,p_cap,reserve,q_cap,light,moisture,stress",
        );
        let stands_out = open(
            "STANDLOG",
            "minute,day_phase,daylight,species,n,mean_q_over_w,mean_p_over_cap,frac_q_lt_1pct,frac_newborn",
        );
        let mut last = std::collections::HashMap::new();
        for st in sim.flora().view().stands {
            last.insert(st.id, (*st, 0));
        }
        DeathLog { out, stands_out, last }
    }

    fn poll(&mut self, sim: &Sim, tick: u64) {
        use std::io::Write;
        if self.out.is_none() && self.stands_out.is_none() {
            return;
        }
        let f = sim.flora().view();
        let w = sim.world();
        let mut next = std::collections::HashMap::with_capacity(f.stands.len());
        for st in f.stands {
            let born = self.last.get(&st.id).map_or(tick, |(_, b)| *b);
            next.insert(st.id, (*st, born));
        }
        if let Some(out) = self.out.as_mut() {
            for (id, (st, born)) in &self.last {
                if next.contains_key(id) {
                    continue;
                }
                let sc = f.config.species(st.species);
                writeln!(
                    out,
                    "{tick},{:.4},{:.3},{:?},{:.0},{:.5},{:.5},{:.5},{:.5},{:.5},{:.5},{:.4},{:.4},{:.4}",
                    w.day_phase(),
                    w.life_daylight(),
                    st.species,
                    (tick - born) as f64 / TICK_HZ as f64,
                    st.wood,
                    sc.alive_min,
                    st.foliage,
                    sc.alpha * st.wood,
                    st.reserve,
                    sc.reserve_cap * st.wood,
                    st.light,
                    st.moisture,
                    st.aeration_stress
                )
                .unwrap();
            }
        }
        if tick % TICKS_PER_MIN == 0
            && let Some(out) = self.stands_out.as_mut()
        {
            for s in Plant::ALL {
                let sc = f.config.species(s);
                let v: Vec<&(cubarium_voxel_flora::Stand, u64)> =
                    next.values().filter(|(st, _)| st.species == s).collect();
                let n = v.len().max(1) as f64;
                let q: f64 = v.iter().map(|(st, _)| st.reserve / st.wood.max(1e-12)).sum::<f64>() / n;
                let p: f64 = v
                    .iter()
                    .map(|(st, _)| st.foliage / (sc.alpha * st.wood).max(1e-12))
                    .sum::<f64>()
                    / n;
                let low = v.iter().filter(|(st, _)| st.reserve < 0.01 * st.wood).count() as f64 / n;
                let young = v
                    .iter()
                    .filter(|(_, b)| tick - b < 600 * TICK_HZ as u64)
                    .count() as f64
                    / n;
                writeln!(
                    out,
                    "{},{:.4},{:.3},{:?},{},{:.4},{:.4},{:.4},{:.4}",
                    tick / TICKS_PER_MIN,
                    w.day_phase(),
                    w.life_daylight(),
                    s,
                    v.len(),
                    q,
                    p,
                    low,
                    young
                )
                .unwrap();
            }
        }
        self.last = next;
    }
}

/// **Lanternjaw recruitment readouts** (`design/handoffs/lanternjaw-recruitment-2026-10-02.md`):
/// observation only, nothing here changes the run. Three kinds of stderr line:
///
/// - `lj_dusk:` at each dusk the fauna layer sees — the dormant eggs' hatch gate, link by
///   link, in the order viable → footfall ≥ threshold → no adult in reach → a host with
///   a free slot in reach → the per-dusk draw → hatched. Each count is of the eggs that
///   passed every link before it; the gates are re-evaluated here from the eggs as they
///   stood before the dusk tick and the bodies as they stand after it (the layer
///   evaluates them in its births phase, between the two), and `hatched` is the ledger's
///   own lanternjaw eggs hatched over that tick (LJ-QUEST: a hatchling with no host in
///   contact hatches too, so `hatched` can exceed `drawn`; was `riders_attached`).
/// - `lj_body:` once per lanternjaw when it leaves the world or the run ends: its rider
///   phase (attach tick, the host's lineage, growth per hour on the host, how it let go
///   and at what age), its free phase (strikes begun, the lowest and last reserve as a
///   share of body, the largest body, whether it reached `birth_body`), and its death
///   cause and age. LJ-HOSTSWITCH: `host` is its last host, `first_host` its first, and
///   `switches` the new hosts it took after outgrowing one; how it let go is of its last.
///   LJ-QUEST: `origin` is the egg it hatched from (`laid`, `founding`, or `-` when not seen
///   hatching), `adult_at` its age at `birth_body`; a hostless hatchling that takes a host
///   is a rider from then.
/// - `lj_chain:` one summary per run: the summed dusk links, riders, free juveniles,
///   adults established, the lineage's strikes, hits, kills, intake and eggs laid over
///   the run, the host switches (LJ-HOSTSWITCH: outgrown riders that set out for a bigger
///   host, new hosts taken, give-ups, ones that grew to drop-off size while looking, and
///   the new hosts by lineage), the first link with zero throughput, and (LJ-QUEST) the
///   hatches by egg origin, laid-egg hatchlings that grew adult, and the hostless
///   hatchlings' quests: set out, hosted, gave up, grew while looking.
struct LjChain {
    line: f64,
    clock_on: bool,
    last_daylight: Option<f64>,
    dusk_now: bool,
    pre_eggs: Vec<cubarium_voxel_fauna::Clutch>,
    pre_riders: std::collections::HashMap<u64, u32>,
    links: [u64; 6],
    dusks: u64,
    off_dusk_hatches: u64,
    bodies: std::collections::BTreeMap<u64, LjBody>,
    done: Vec<LjBody>,
    start: cubarium_voxel_fauna::FaunaLedger,
    /// ECO-LJ-YOUNG: the tick this process began at (a body born at or after it was seen
    /// hatching here).
    start_tick: u64,
    start_switch: cubarium_voxel_fauna::HostSwitchTally,
    last_deaths: [u64; Departure::COUNT],
    /// LJ-QUEST: before a dusk tick, the clock, the next body id and the eggs died so far, to
    /// tell which eggs hatched over it and which new bodies they became.
    pre_tick: u64,
    pre_births: u64,
    pre_died: u64,
    /// LJ-QUEST: eggs hatched this process, laid and founding (the serial rule), and ones the
    /// tick's deaths left ambiguous.
    hatched_laid: u64,
    hatched_founding: u64,
    hatched_unknown: u64,
}

#[derive(Clone, Copy, Default)]
struct LjBody {
    id: u64,
    born_tick: u64,
    rider: bool,
    host_lineage: Option<Founder>,
    host_id: Option<u64>,
    first_host: Option<Founder>,
    switches: u32,
    attach_body: f64,
    detach: Option<(&'static str, u64, f64)>,
    strikes: u64,
    striking: bool,
    min_reserve_share: f64,
    last_reserve_share: f64,
    max_body: f64,
    adult: bool,
    death: Option<(&'static str, u64)>,
    last_age: u64,
    last_body: f64,
    /// LJ-QUEST: hatched from a laid egg (`Some(true)`), a founding one (`Some(false)`), or
    /// not seen hatching (alive at the start, or an ambiguous dusk).
    laid: Option<bool>,
    /// The age it reached `birth_body` at, ticks.
    adult_age: Option<u64>,
}

const LJ_LINKS: [&str; 6] = ["viable", "footfall", "unblocked", "host", "drawn", "hatched"];

impl LjChain {
    fn new(sim: &Sim) -> LjChain {
        let fa = sim.fauna().view();
        let cfg = sim.world().view().config;
        let mut lj = LjChain {
            line: fa.config.life.day_line,
            clock_on: cfg.day.mode != cubarium_voxel::weather::DayMode::Off,
            last_daylight: None,
            dusk_now: false,
            pre_eggs: Vec::new(),
            pre_riders: Default::default(),
            links: [0; 6],
            dusks: 0,
            off_dusk_hatches: 0,
            bodies: Default::default(),
            done: Vec::new(),
            start: fa.ledger.clone(),
            start_tick: fa.tick,
            start_switch: sim.fauna().host_switches(),
            last_deaths: fa.ledger.deaths_by_founder_cause[Founder::Lanternjaw.index()],
            pre_tick: 0,
            pre_births: 0,
            pre_died: 0,
            hatched_laid: 0,
            hatched_founding: 0,
            hatched_unknown: 0,
        };
        lj.track(sim);
        lj
    }

    /// Before a step: the daylight the fauna layer will read this tick (the clock advances
    /// after the fauna leg), so whether this tick is its dusk, and at a dusk the eggs and
    /// the hosts' rider counts as they stand before it.
    fn before(&mut self, sim: &Sim) {
        let daylight = sim.world().life_daylight();
        self.dusk_now = self.clock_on
            && self.last_daylight.is_some_and(|b| b >= self.line)
            && daylight < self.line;
        self.last_daylight = Some(daylight);
        if !self.dusk_now {
            return;
        }
        let fa = sim.fauna().view();
        self.pre_eggs = fa.clutches.iter().filter(|c| c.dormancy.is_some()).copied().collect();
        self.pre_tick = fa.tick;
        self.pre_births = fa.ledger.births;
        self.pre_died = fa.ledger.eggs_died;
        self.pre_riders.clear();
        for a in fa.animals {
            if let Some(h) = a.attached {
                *self.pre_riders.entry(h.host).or_default() += 1;
            }
        }
    }

    fn after(&mut self, sim: &Sim, hatched_before: u64) {
        let fa = sim.fauna().view();
        // LJ-QUEST: a hatch is an egg hatched (on a host or, questing, hostless), not a rider
        // attached.
        let hatched = fa.ledger.eggs_hatched_by_founder[Founder::Lanternjaw.index()] - hatched_before;
        if self.dusk_now {
            self.dusk(sim, hatched);
        } else if hatched > 0 {
            self.off_dusk_hatches += hatched;
        }
        let origins = if self.dusk_now && hatched > 0 { self.origins(sim) } else { Vec::new() };
        self.track(sim);
        for (id, laid) in origins {
            if let Some(b) = self.bodies.get_mut(&id) {
                b.laid = laid;
            }
        }
    }

    /// LJ-QUEST: the dusk's new lanternjaws and the eggs they hatched from. The egg pass
    /// hatches eggs in bank order, each the next body id, after every other birth of the
    /// tick, so the new lanternjaws by id are the hatched eggs in bank order. An egg gone
    /// over the tick hatched unless it died: with deaths, the ones past their viability are
    /// taken as the dead, and if that does not account for the deaths the dusk's hatchlings
    /// are left unclassified.
    fn origins(&mut self, sim: &Sim) -> Vec<(u64, Option<bool>)> {
        let fa = sim.fauna().view();
        let lj = Founder::Lanternjaw;
        let left: std::collections::HashSet<u64> =
            fa.clutches.iter().filter_map(|c| c.dormancy.map(|d| d.serial)).collect();
        let gone: Vec<&cubarium_voxel_fauna::Clutch> = self
            .pre_eggs
            .iter()
            .filter(|c| c.lineage == lj && c.dormancy.is_some_and(|d| !left.contains(&d.serial)))
            .collect();
        let died = fa.ledger.eggs_died - self.pre_died;
        let pre_tick = self.pre_tick;
        let expired = |c: &cubarium_voxel_fauna::Clutch| c.dormancy.is_some_and(|d| pre_tick >= d.viable_until_tick);
        let hatched: Option<Vec<&cubarium_voxel_fauna::Clutch>> = if died == 0 {
            Some(gone.clone())
        } else if gone.iter().filter(|c| expired(c)).count() as u64 == died {
            Some(gone.iter().filter(|c| !expired(c)).copied().collect())
        } else {
            None
        };
        let young: Vec<u64> = fa
            .animals
            .iter()
            .filter(|a| a.founder == Some(lj) && a.id >= self.pre_births)
            .map(|a| a.id)
            .collect();
        let buried = fa.ledger.eggs_buried;
        match hatched {
            Some(eggs) if eggs.len() == young.len() => young
                .into_iter()
                .zip(eggs)
                .map(|(id, c)| {
                    let laid = c.dormancy.is_some_and(|d| d.serial >= buried);
                    if laid {
                        self.hatched_laid += 1;
                    } else {
                        self.hatched_founding += 1;
                    }
                    (id, Some(laid))
                })
                .collect(),
            _ => {
                self.hatched_unknown += young.len() as u64;
                young.into_iter().map(|id| (id, None)).collect()
            }
        }
    }

    /// LJ-QUEST: hatchlings of laid eggs (this process) that reached adulthood.
    fn laid_recruits(&self) -> usize {
        self.done.iter().chain(self.bodies.values()).filter(|b| b.laid == Some(true) && b.adult).count()
    }

    /// ECO-LJ-YOUNG: the young hatched this process that never had a host (hatched with none
    /// in contact and found none, so lived free): `[hatched, starved, died otherwise, alive]`.
    /// A death's cause is the tick's lineage row as [`LjChain::track`] reads it, so with
    /// several lanternjaws leaving in one tick the split is approximate (the total is not).
    fn hostless(&self) -> [u64; 4] {
        let mut n = [0u64; 4];
        let young = self.done.iter().chain(self.bodies.values()).filter(|b| b.born_tick >= self.start_tick && !b.rider && b.first_host.is_none());
        for b in young {
            n[0] += 1;
            match b.death {
                Some(("starved", _)) => n[1] += 1,
                Some(_) => n[2] += 1,
                None => n[3] += 1,
            }
        }
        n
    }

    fn dusk(&mut self, sim: &Sim, hatched: u64) {
        let fa = sim.fauna().view();
        let wv = sim.world().view();
        let v = wv.config.voxel_m;
        let ring = f64::from(wv.config.width) * v;
        let day_ticks = cubarium_voxel::ticks_at_least_one(wv.config.day.length_min * 60.0);
        let pc = fa.config.predation;
        let tick = fa.tick;
        let mut n = [0u64; 6];
        n[5] = hatched;
        let wrap = |ex: f64, ez: f64, a: &cubarium_voxel_fauna::Animal| {
            let mut dx = (a.pose.x - ex).rem_euclid(ring);
            if dx > 0.5 * ring {
                dx -= ring;
            }
            let dz = a.pose.z - ez;
            (dx * dx + dz * dz).sqrt()
        };
        for c in &self.pre_eggs {
            let Some(mut d) = c.dormancy else { continue };
            let phys = fa.config.founder(c.lineage);
            if tick >= d.viable_until_tick || c.organic < phys.core.body_min {
                continue;
            }
            n[0] += 1;
            let (ex, ez) = ((f64::from(c.site.x) + 0.5) * v, (f64::from(c.site.z) + 0.5) * v);
            let mut adults_m: Vec<f64> = Vec::new();
            for a in fa.animals {
                let Some(f) = a.founder else { continue };
                let dist = wrap(ex, ez, a);
                if f == c.lineage && a.body >= phys.core.birth_body {
                    adults_m.push(dist);
                }
                if phys.hunter.is_some_and(|h| h.hunts(f))
                    && dist <= pc.footfall_radius_m
                    && cubarium_voxel_fauna::tremor_of(a, dist, pc.tremor_near_m)
                        >= pc.footfall_tremor_min
                {
                    d.hear(a.id, tick);
                }
            }
            let heard = d.footfall(tick, day_ticks);
            if heard < d.threshold {
                continue;
            }
            n[1] += 1;
            if !cubarium_voxel_fauna::egg_hatches(&pc, d.threshold, heard, true, adults_m) {
                continue;
            }
            n[2] += 1;
            let host = fa.animals.iter().any(|a| {
                a.founder != Some(c.lineage)
                    && a.attached.is_none()
                    && wrap(ex, ez, a) <= fa.config.parasite_attach_radius_m
                    && self.pre_riders.get(&a.id).copied().unwrap_or(0) < fa.config.parasite_max_per_host
                    && cubarium_voxel_fauna::host_bears(fa.config, phys.core.body_min, a.body)
            });
            if !host {
                continue;
            }
            n[3] += 1;
            if cubarium_voxel_fauna::hatch_draw(fa.config.hatch_chance_per_dusk, wv.config.seed, d.serial, tick) {
                n[4] += 1;
            }
        }
        self.dusks += 1;
        for k in 0..6 {
            self.links[k] += n[k];
        }
        eprintln!(
            "lj_dusk: tick={tick} min={:.1} eggs={} viable={} footfall={} unblocked={} host={} drawn={} hatched={}",
            tick as f64 / TICKS_PER_MIN as f64,
            self.pre_eggs.len(),
            n[0], n[1], n[2], n[3], n[4], n[5]
        );
    }

    /// Every tick: each lanternjaw's phase, strikes, reserve and departure.
    fn track(&mut self, sim: &Sim) {
        let fa = sim.fauna().view();
        let lj = Founder::Lanternjaw;
        let birth_body = fa.config.founder(lj).core.birth_body;
        let mut seen = 0usize;
        for a in fa.animals.iter().filter(|a| a.founder == Some(lj)) {
            seen += 1;
            let b = self.bodies.entry(a.id).or_insert_with(|| {
                let host = a.attached.and_then(|h| fa.animal(h.host));
                LjBody {
                    id: a.id,
                    born_tick: fa.tick.saturating_sub(a.age_ticks),
                    rider: a.attached.is_some(),
                    host_lineage: host.and_then(|h| h.founder),
                    host_id: host.map(|h| h.id),
                    first_host: host.and_then(|h| h.founder),
                    attach_body: a.body,
                    min_reserve_share: f64::INFINITY,
                    ..LjBody::default()
                }
            });
            // LJ-QUEST: a hostless hatchling that took its first host is a rider from here.
            if !b.rider && b.detach.is_none() && b.death.is_none() {
                if let Some(h) = a.attached.and_then(|h| fa.animal(h.host)) {
                    b.rider = true;
                    b.host_lineage = h.founder;
                    b.host_id = Some(h.id);
                    b.first_host = h.founder;
                    b.attach_body = a.body;
                }
            }
            // LJ-HOSTSWITCH: an outgrown rider that took a new host rides again.
            if b.rider && b.detach.is_some() && b.death.is_none() {
                if let Some(h) = a.attached.and_then(|h| fa.animal(h.host)) {
                    b.switches += 1;
                    b.detach = None;
                    b.host_lineage = h.founder;
                    b.host_id = Some(h.id);
                }
            }
            if b.rider && b.detach.is_none() && a.attached.is_none() {
                let line = fa.config.parasite_detach_body_fraction
                    * cubarium_voxel_fauna::effective_config(fa.config, a).body_max;
                // LANTERNJAW-LIFE: below the line, a rider whose host still stands let go of
                // it because it outgrew it; one whose host left was freed.
                let cause = if a.body >= line {
                    "dropoff"
                } else if b.host_id.is_some_and(|h| fa.animal(h).is_some()) {
                    "outgrown"
                } else {
                    "freed"
                };
                b.detach = Some((cause, a.age_ticks, a.body));
            }
            if a.attached.is_none() {
                let share = a.reserve / a.body.max(1e-12);
                b.min_reserve_share = b.min_reserve_share.min(share);
                b.last_reserve_share = share;
                if a.strike.is_some() && !b.striking {
                    b.strikes += 1;
                }
            }
            b.striking = a.strike.is_some();
            b.max_body = b.max_body.max(a.body);
            if !b.adult && a.body >= birth_body {
                b.adult_age = Some(a.age_ticks);
            }
            b.adult |= a.body >= birth_body;
            b.last_age = a.age_ticks;
            b.last_body = a.body;
        }
        if seen == self.bodies.len() {
            return;
        }
        // Departures this tick: their causes from the lineage's ledger row.
        let row = fa.ledger.deaths_by_founder_cause[lj.index()];
        let mut causes: Vec<&'static str> = Vec::new();
        for (k, cause) in Departure::ALL.iter().enumerate() {
            for _ in self.last_deaths[k]..row[k] {
                causes.push(cause.name());
            }
        }
        self.last_deaths = row;
        let gone: Vec<u64> =
            self.bodies.keys().copied().filter(|id| fa.animal(*id).is_none()).collect();
        for (i, id) in gone.into_iter().enumerate() {
            let mut b = self.bodies.remove(&id).expect("tracked");
            let cause = if causes.len() == 1 || i < causes.len() {
                causes[i.min(causes.len() - 1)]
            } else {
                "unbooked"
            };
            if b.rider && b.detach.is_none() {
                b.detach = Some(("died_riding", b.last_age, b.last_body));
            }
            b.death = Some((cause, b.last_age));
            Self::print(&b, fa.tick);
            self.done.push(b);
        }
    }

    fn print(b: &LjBody, tick: u64) {
        let h = |t: u64| t as f64 / (3600.0 * f64::from(TICK_HZ));
        let (rider, growth) = match (b.rider, b.detach) {
            (false, _) => ("never".to_string(), "-".to_string()),
            (true, Some((cause, age, body))) => (
                format!("{cause}@{:.2}h", h(age)),
                format!("{:.5}", (body - b.attach_body) / h(age).max(1e-9)),
            ),
            (true, None) => (
                format!("riding@{:.2}h", h(b.last_age)),
                format!("{:.5}", (b.last_body - b.attach_body) / h(b.last_age).max(1e-9)),
            ),
        };
        let death = b.death.map_or("alive".to_string(), |(c, age)| format!("{c}@{:.2}h", h(age)));
        let min_r = if b.min_reserve_share.is_finite() {
            format!("{:.3}", b.min_reserve_share)
        } else {
            "-".to_string()
        };
        eprintln!(
            "lj_body: id={} born_min={:.1} host={} first_host={} switches={} rider={} growth_per_h={} attach_body={:.5} \
             strikes={} min_reserve_share={} last_reserve_share={:.3} max_body={:.5} adult={} death={} tick={} \
             origin={} adult_at={}",
            b.id,
            b.born_tick as f64 / TICKS_PER_MIN as f64,
            b.host_lineage.map_or("-", |f| f.name()),
            b.first_host.map_or("-", |f| f.name()),
            b.switches,
            rider,
            growth,
            b.attach_body,
            b.strikes,
            min_r,
            b.last_reserve_share,
            b.max_body,
            b.adult,
            death,
            tick,
            b.laid.map_or("-", |l| if l { "laid" } else { "founding" }),
            b.adult_age.map_or("-".to_string(), |age| format!("{:.2}h", h(age))),
        );
    }

    fn summary(&mut self, sim: &Sim) {
        let fa = sim.fauna().view();
        for b in self.bodies.values() {
            Self::print(b, fa.tick);
        }
        let all: Vec<LjBody> = self.done.iter().chain(self.bodies.values()).copied().collect();
        let k = Founder::Lanternjaw.index();
        let (l, s) = (fa.ledger, &self.start);
        let kills: u64 = (0..cubarium_voxel_fauna::Founder::COUNT)
            .map(|f| {
                let i = Departure::Killed { by: Founder::Lanternjaw }.index();
                l.deaths_by_founder_cause[f][i] - s.deaths_by_founder_cause[f][i]
            })
            .sum();
        let riders = all.iter().filter(|b| b.rider).count();
        let detached = all.iter().filter(|b| b.rider && matches!(b.detach, Some((c, ..)) if c != "died_riding")).count();
        let free_juv = all
            .iter()
            .filter(|b| !b.rider || matches!(b.detach, Some((c, ..)) if c != "died_riding"))
            .count();
        let adults = all.iter().filter(|b| b.adult).count();
        let eggs_laid = l.eggs_laid_by_founder[k] - s.eggs_laid_by_founder[k];
        let mut chain: Vec<(&str, u64)> = LJ_LINKS.iter().zip(self.links).map(|(n, c)| (*n, c)).collect();
        chain.push(("detached", detached as u64));
        chain.push(("adult", adults as u64));
        chain.push(("bred", eggs_laid));
        let first = chain.iter().find(|(_, c)| *c == 0).map_or("none", |(n, _)| n);
        let sw = sim.fauna().host_switches();
        let q = sim.fauna().hatch_quests();
        let hosts: Vec<String> = Founder::ALL
            .iter()
            .filter_map(|f| {
                let n = sw.by_host[f.index()] - self.start_switch.by_host[f.index()];
                (n > 0).then(|| format!("{}:{n}", f.name()))
            })
            .collect();
        let switch_hosts = if hosts.is_empty() { "-".to_string() } else { hosts.join(",") };
        eprintln!(
            "lj_chain: dusks={} viable={} footfall={} unblocked={} host={} drawn={} hatched={} \
             off_dusk_hatches={} riders={} detached={} free_bodies={} adults={} strikes={} hits={} \
             kills={} intake={:.5} carrion={:.5} eggs_laid={} eggs_died={} switch_tried={} switch_made={} \
             switch_gave_up={} switch_grew={} switch_hosts={} first_zero={} \
             hatched_laid={} hatched_founding={} hatched_unclassified={} laid_recruits={} \
             quests={} quest_hosted={} quest_gave_up={} quest_grew={}",
            self.dusks,
            self.links[0], self.links[1], self.links[2], self.links[3], self.links[4], self.links[5],
            self.off_dusk_hatches,
            riders,
            detached,
            free_juv,
            adults,
            l.strikes_by_founder[k] - s.strikes_by_founder[k],
            l.hits_by_founder[k] - s.hits_by_founder[k],
            kills,
            l.assimilated_by_founder[k] - s.assimilated_by_founder[k],
            l.eaten_carrion_by_founder[k] - s.eaten_carrion_by_founder[k],
            eggs_laid,
            l.eggs_died - s.eggs_died,
            sw.tried - self.start_switch.tried,
            sw.made - self.start_switch.made,
            sw.gave_up - self.start_switch.gave_up,
            sw.grew - self.start_switch.grew,
            switch_hosts,
            first,
            self.hatched_laid,
            self.hatched_founding,
            self.hatched_unknown,
            self.laid_recruits(),
            q.set_out,
            q.hosted,
            q.gave_up,
            q.grew,
        );
    }
}

/// **VINE-FRUIT's readout** (2026-10-09; a diagnostic, never scored): the latticevine's
/// flower-to-fruit chain and the seedporter's reach to it, sampled once a second. One
/// `vine:` line at the end of the run:
///
/// - flowers opened, their mean nectar, and how many visits each had when it closed;
/// - bunches set (visited / not) and the fruit set per bunch;
/// - the fruit seen standing (mean), what of it was eaten and what fell uneaten;
/// - where the bunches hang: underside faces, the mean height above the floor in front, and
///   the share whose wall carries cover at that floor (what a seedporter climbs from);
/// - per seedporter-second: awake and hungry (its eating latch on), a vine bunch within
///   its still-object sight range, a vine bunch as its food track, on a vine (perched or
///   climbing), and vine fruit bites.
struct VineLog {
    open: std::collections::HashMap<(u32, u32, u32, u8), (u16, f64)>,
    fruiting: std::collections::HashMap<(u32, u32, u32, u8), f64>,
    flowers: u64,
    nectar_sum: f64,
    visits_hist: [u64; 3],
    bunches: [u64; 2],
    bunch_fruit: [f64; 2],
    fell: f64,
    standing: f64,
    samples: u64,
    under: u64,
    height_sum: f64,
    cover_at_floor: u64,
    sp: [u64; 6],
    /// VINE-C: bellwing-seconds perched, by [`cubarium_voxel_fauna::PerchKind::ALL`], and
    /// bellwing-seconds in all.
    bw_perch: [u64; 4],
    bw_s: u64,
    /// GC-PERCH: bellwing-seconds perched on a ground-cover field cell's cover.
    bw_field: u64,
    /// POLLINATION: the vine blooms open now (by [`cubarium_voxel_flora::Face::bloom`]):
    /// whether any face was visited and the most faces seen open at once.
    blooms_open: std::collections::HashMap<cubarium_voxel_flora::Face, (bool, u32)>,
    /// Vine blooms opened, closed, closed visited, their faces summed at close, and the
    /// squares of those (POLLINATION-3: the bloom the average face flowers in, `Σn²/Σn`).
    blooms: [u64; 5],
    /// POLLINATION: lanternberries in flower now, by stand id: the visits seen.
    lantern_open: std::collections::HashMap<u64, u32>,
    /// Lanternberry flowerings closed, closed visited, the visits they closed with, and the
    /// fruit their crops set at (organic).
    lantern: [u64; 3],
    lantern_set: f64,
    /// BLOOMCROWN-FRUIT: the same for bloomcrowns.
    crown_open: std::collections::HashMap<u64, u32>,
    crown: [u64; 3],
    crown_set: f64,
}

fn face_key(f: &cubarium_voxel_flora::Face) -> (u32, u32, u32, u8) {
    use cubarium_voxel_flora::FaceDir as D;
    let d = match f.dir { D::PosX => 0, D::NegX => 1, D::PosZ => 2, D::NegZ => 3, D::Down => 4 };
    (f.x, f.y, f.z, d)
}

impl VineLog {
    fn new() -> VineLog {
        VineLog {
            open: Default::default(),
            fruiting: Default::default(),
            flowers: 0,
            nectar_sum: 0.0,
            visits_hist: [0; 3],
            bunches: [0; 2],
            bunch_fruit: [0.0; 2],
            fell: 0.0,
            standing: 0.0,
            samples: 0,
            under: 0,
            height_sum: 0.0,
            cover_at_floor: 0,
            sp: [0; 6],
            bw_perch: [0; 4],
            bw_s: 0,
            bw_field: 0,
            blooms_open: Default::default(),
            blooms: [0; 5],
            lantern_open: Default::default(),
            lantern: [0; 3],
            lantern_set: 0.0,
            crown_open: Default::default(),
            crown: [0; 3],
            crown_set: 0.0,
        }
    }

    fn poll(&mut self, sim: &Sim, tick: u64, start: &SummaryStart) {
        use cubarium_voxel_flora::SpurPhase;
        if tick % u64::from(TICK_HZ) != 0 {
            return;
        }
        let fv = sim.flora().view();
        let world = sim.world().view();
        let faces = fv.cover.faces();
        let mut now_open = std::collections::HashMap::new();
        let mut now_fruit = std::collections::HashMap::new();
        for c in &faces {
            let k = face_key(&c.face);
            match c.spur {
                SpurPhase::Flower => {
                    let max_nectar = self.open.get(&k).map_or(c.nectar, |o| o.1.max(c.nectar));
                    if !self.open.contains_key(&k) {
                        self.flowers += 1;
                    }
                    now_open.insert(k, (c.visits, max_nectar));
                }
                SpurPhase::Fruit => {
                    if !self.fruiting.contains_key(&k) {
                        let visited = self.open.get(&k).is_some_and(|o| o.0 > 0) || c.visits > 0;
                        self.bunches[usize::from(visited)] += 1;
                        self.bunch_fruit[usize::from(visited)] += c.fruit;
                        if c.face.dir.is_underside() {
                            self.under += 1;
                        } else if let Some((x, y, z)) = c.face.front(&world) {
                            let mut fy = y as i64 - 1;
                            while fy >= 0 && !world.is_solid(i64::from(x), fy as u32, z) {
                                fy -= 1;
                            }
                            let rows = y as i64 - fy - 1;
                            self.height_sum += rows as f64 * world.config.voxel_m;
                            let base = (fy + 1) as u32;
                            let covered = (base..=base + 1).any(|r| {
                                fv.cover
                                    .face(cubarium_voxel_flora::Face::new(c.face.x, r, c.face.z, c.face.dir))
                                    .is_some()
                            });
                            self.cover_at_floor += u64::from(covered);
                        }
                    }
                    now_fruit.insert(k, c.fruit);
                }
                _ => {}
            }
        }
        for (k, o) in &self.open {
            if !now_open.contains_key(k) {
                self.visits_hist[usize::from(o.0.min(2))] += 1;
                self.nectar_sum += o.1;
            }
        }
        for (k, last) in &self.fruiting {
            if !now_fruit.contains_key(k) {
                // Eaten to nothing drops the face out of fruit with 0 left; a spent bunch
                // falls with what it still held at the last sample.
                self.fell += *last;
            }
        }
        self.open = now_open;
        self.fruiting = now_fruit;
        // POLLINATION: the blooms (a cluster of faces opening together), and the
        // lanternberry flowerings, each closed with the visits it had.
        let mut now_blooms: std::collections::HashMap<cubarium_voxel_flora::Face, (bool, u32)> = Default::default();
        for c in faces.iter().filter(|c| c.spur == SpurPhase::Flower) {
            let e = now_blooms.entry(fv.cover.bloom_of(c.face)).or_insert((false, 0));
            e.0 |= c.visits > 0;
            e.1 += 1;
        }
        for (b, e) in now_blooms.iter_mut() {
            match self.blooms_open.get(b) {
                Some(was) => {
                    e.0 |= was.0;
                    e.1 = e.1.max(was.1);
                }
                None => self.blooms[0] += 1,
            }
        }
        for (b, was) in &self.blooms_open {
            if !now_blooms.contains_key(b) {
                self.blooms[1] += 1;
                self.blooms[2] += u64::from(was.0);
                self.blooms[3] += u64::from(was.1);
                self.blooms[4] += u64::from(was.1) * u64::from(was.1);
            }
        }
        self.blooms_open = now_blooms;
        let mut now_lantern: std::collections::HashMap<u64, u32> = Default::default();
        for st in fv.stands.iter().filter(|s| s.species == cubarium_voxel_flora::Species::Lanternberry) {
            match st.crop.phase {
                cubarium_voxel_flora::CropPhase::Flower => {
                    now_lantern.insert(st.id, st.crop.visits);
                }
                cubarium_voxel_flora::CropPhase::Fruit => {
                    if let Some(&v) = self.lantern_open.get(&st.id) {
                        let v = v.max(st.crop.visits);
                        self.lantern[0] += 1;
                        self.lantern[1] += u64::from(v > 0);
                        self.lantern[2] += u64::from(v);
                        self.lantern_set += st.crop.to_make + st.fruit;
                    }
                }
                _ => {}
            }
        }
        self.lantern_open = now_lantern;
        let mut now_crown: std::collections::HashMap<u64, u32> = Default::default();
        for st in fv.stands.iter().filter(|s| s.species == cubarium_voxel_flora::Species::Bloomcrown) {
            match st.crop.phase {
                cubarium_voxel_flora::CropPhase::Flower => {
                    now_crown.insert(st.id, st.crop.visits);
                }
                cubarium_voxel_flora::CropPhase::Fruit => {
                    if let Some(&v) = self.crown_open.get(&st.id) {
                        let v = v.max(st.crop.visits);
                        self.crown[0] += 1;
                        self.crown[1] += u64::from(v > 0);
                        self.crown[2] += u64::from(v);
                        self.crown_set += st.crop.to_make + st.fruit;
                    }
                }
                _ => {}
            }
        }
        self.crown_open = now_crown;
        self.standing += faces.iter().map(|c| c.fruit).sum::<f64>();
        self.samples += 1;

        // Seedporters.
        let fauna = sim.fauna();
        let fa = fauna.view();
        let phys = fauna.config().founder(Founder::Seedporter);
        let day = sim.world().life_daylight() >= fa.config.life.day_line;
        let range = phys.senses.sight_range_m(day) * phys.senses.sight_still_fraction.max(0.0);
        let v = world.config.voxel_m;
        let ring = f64::from(world.config.width) * v;
        let bunches: Vec<(f64, f64, f64)> = faces
            .iter()
            .filter(|c| c.fruit > 0.0 && !c.face.dir.is_underside())
            .filter_map(|c| c.face.front(&world))
            .map(|(x, y, z)| ((f64::from(x) + 0.5) * v, (f64::from(y) + 0.5) * v, (f64::from(z) + 0.5) * v))
            .collect();
        let food = cubarium_voxel_fauna::perception::class::FOOD as usize;
        for a in fa.animals.iter().filter(|a| a.founder == Some(Founder::Seedporter)) {
            self.sp[0] += 1;
            if a.eating {
                self.sp[1] += 1;
            }
            let near = bunches.iter().any(|&(x, y, z)| {
                let dx = (x - a.pose.x).rem_euclid(ring);
                let dx = dx.min(ring - dx);
                (dx * dx + (z - a.pose.z).powi(2) + (y - a.pose.y_m).powi(2)).sqrt() <= range
            });
            self.sp[2] += u64::from(near);
            let tracked = fauna.percept(a.id).is_some_and(|p| {
                let t = p.best[food];
                t.known && t.id >> 62 == 3 && fa.tick.saturating_sub(t.tick) <= u64::from(TICK_HZ)
            });
            self.sp[3] += u64::from(tracked);
            let on_vine = a.mobility.perch.is_some_and(|p| matches!(p.anchor, cubarium_voxel_fauna::PerchAnchor::Vine(_)));
            self.sp[4] += u64::from(on_vine);
        }
        self.sp[5] = fa.ledger.fruit_bites_by_source[1] - start.fauna.fruit_bites_by_source[1];
        // VINE-C: where bellwings rest.
        for a in fa.animals.iter().filter(|a| a.founder == Some(Founder::Bellwing)) {
            self.bw_s += 1;
            if a.mobility.mode == cubarium_voxel_fauna::MobilityMode::Perched {
                if let Some(p) = a.mobility.perch {
                    self.bw_perch[p.kind.index()] += 1;
                    self.bw_field += u64::from(matches!(p.anchor, cubarium_voxel_fauna::PerchAnchor::Field { .. }));
                }
            }
        }
    }

    fn summary(&self, sim: &Sim, start: &SummaryStart) {
        let l = start.fauna(sim.fauna().view().ledger);
        let fl = start.flora(sim.flora().view().ledger);
        let closed = self.visits_hist.iter().sum::<u64>().max(1) as f64;
        let wall = (self.bunches[0] + self.bunches[1]).saturating_sub(self.under).max(1) as f64;
        eprintln!(
            "vine: flowers={} nectar_per_flower={:.6} visits_0/1/2+={}/{}/{} visit_events={} \
             bunches_floor/visited={}/{} fruit_per_bunch_floor/visited={:.6}/{:.6} \
             fruit_set={:.6} standing_mean={:.6} fell={:.6} eaten_vine={:.6} eaten_stand={:.6} \
             under_bunches={} wall_bunch_height_m={:.2} wall_bunches_cover_at_floor={:.2} \
             sp_s={} hungry_s={} vine_bunch_in_sight_s={} tracking_vine_s={} on_vine_s={} vine_bites={}",
            self.flowers,
            self.nectar_sum / closed,
            self.visits_hist[0],
            self.visits_hist[1],
            self.visits_hist[2],
            fl.flower_visits[1],
            self.bunches[0],
            self.bunches[1],
            self.bunch_fruit[0] / self.bunches[0].max(1) as f64,
            self.bunch_fruit[1] / self.bunches[1].max(1) as f64,
            self.bunch_fruit[0] + self.bunch_fruit[1],
            self.standing / self.samples.max(1) as f64,
            self.fell,
            l.fruit_eaten_by_source[1],
            l.fruit_eaten_by_source[0],
            self.under,
            self.height_sum / wall,
            self.cover_at_floor as f64 / wall,
            self.sp[0],
            self.sp[1],
            self.sp[2],
            self.sp[3],
            self.sp[4],
            self.sp[5],
        );
        // POLLINATION (2026-10-22): the per-bloom sip ledger (bellwing sips by the kind of
        // bloom), vine blooms (faces opening together) and how many were visited, and the
        // lanternberry flowerings, their visits and the fruit their crops set at.
        let sk = &l.sips_by_kind;
        let lb = self.lantern[0].max(1) as f64;
        let bl = self.blooms[1].max(1) as f64;
        eprintln!(
            "blooms: sips bloomcrown/lanternberry/vine/other={}/{}/{}/{} vine_blooms opened/closed={}/{}              visited_share={:.4} faces_per_bloom={:.2} faces_per_bloom_by_face={:.2} vine_fruit_set={:.6} lantern_flowerings={}              lantern_visited_share={:.4} lantern_visits_per_flowering={:.3} lantern_fruit_set={:.6}",
            sk[0], sk[1], sk[2], sk[3],
            self.blooms[0],
            self.blooms[1],
            self.blooms[2] as f64 / bl,
            self.blooms[3] as f64 / bl,
            self.blooms[4] as f64 / self.blooms[3].max(1) as f64,
            self.bunch_fruit[0] + self.bunch_fruit[1],
            self.lantern[0],
            self.lantern[1] as f64 / lb,
            self.lantern[2] as f64 / lb,
            self.lantern_set,
        );
        // BLOOMCROWN-FRUIT: the bloomcrown's flowerings (closed in the session), their visits
        // and the fruit their crops set at, and its fruit made, fallen, sown and eaten.
        let k = cubarium_voxel_flora::Species::Bloomcrown.index();
        let cb = self.crown[0].max(1) as f64;
        eprintln!(
            "bloomcrown_fruit: flowerings={} visited_share={:.4} visits_per_flowering={:.3} visits={} set={:.4} \
             crops_floor/visited={}/{} made={:.4} fell={:.4} sown={:.4} eaten={:.4} sips={}",
            self.crown[0],
            self.crown[1] as f64 / cb,
            self.crown[2] as f64 / cb,
            self.crown[2],
            self.crown_set,
            fl.crops_set_by[k][0],
            fl.crops_set_by[k][1],
            fl.fruit_made[k],
            fl.fruit_fell[k],
            fl.fruit_sown[k],
            l.fruit_eaten_by_plant[k],
            sk[0],
        );
        // SEEDPORTER-POLLEN: the vine visits by contact (a body that carries pollen brushing
        // open flowers as it moves), by lineage, kept apart from the sips (the rest of the
        // plant layer's vine visits).
        let contact: u64 = l.contact_visits_by_founder.iter().sum();
        eprintln!(
            "vine_pollen: visit_events={} by_contact={} by_sip={} contact_seedporter={} flowers_visited_share={:.4}",
            fl.flower_visits[1],
            contact,
            fl.flower_visits[1].saturating_sub(contact),
            l.contact_visits_by_founder[Founder::Seedporter.index()],
            (self.visits_hist[1] + self.visits_hist[2]) as f64 / closed,
        );
        // VINE-C's nest readout: the bellwing's clutches and where, its hatchlings, the nest
        // reflex's samples, where it perches, and how many live at the end.
        let b = Founder::Bellwing.index();
        let fa = sim.fauna().view();
        let alive = fa.animals.iter().filter(|a| a.founder == Some(Founder::Bellwing)).count();
        let eggs_waiting: u64 = fa.clutches.iter().filter(|c| c.lineage == Founder::Bellwing).map(|c| u64::from(c.count)).sum();
        let bs = self.bw_s.max(1) as f64;
        eprintln!(
            "nest: bellwing clutches={} on_vine={} eggs_laid={} eggs_waiting={} hatched={} eggs_lost={} \
             nest_holds={} nest_searches={} alive_end={} perched_share face/crown_top/vine_face/underside={:.3}/{:.3}/{:.3}/{:.3} on_field_cover={:.3}",
            l.clutches_by_founder[b],
            l.vine_clutches_by_founder[b],
            l.eggs_laid_by_founder[b],
            eggs_waiting,
            l.eggs_hatched_by_founder[b],
            l.eggs_lost_by_founder[b],
            l.nest_holds_by_founder[b],
            l.nest_searches_by_founder[b],
            alive,
            self.bw_perch[0] as f64 / bs,
            self.bw_perch[1] as f64 / bs,
            self.bw_perch[2] as f64 / bs,
            self.bw_perch[3] as f64 / bs,
            self.bw_field as f64 / bs,
        );
    }
}

#[cfg(test)]
mod session_summary_tests {
    use super::*;

    fn carried_ledgers(n: u64, q: f64) -> SummaryStart {
        let mut start = SummaryStart::default();
        start.loaded = true;
        macro_rules! fauna_counts {
            ($($field:ident),+ $(,)?) => { $(start.fauna.$field.fill(n);)+ };
        }
        fauna_counts!(
            alive_ticks_by_founder,
            alive_day_ticks_by_founder,
            awake_ticks_by_founder,
            awake_day_ticks_by_founder,
            rest_bouts_by_founder,
            alarm_wakes_by_founder,
            paced_ticks_by_founder,
            paused_ticks_by_founder,
            fruit_bites_by_source,
            contact_visits_by_founder,
            clutches_by_founder,
            vine_clutches_by_founder,
            eggs_laid_by_founder,
            eggs_hatched_by_founder,
            eggs_lost_by_founder,
            nest_holds_by_founder,
            nest_searches_by_founder,
            nest_refusals_by_founder,
        );
        start.fauna.swallowed_by_founder.fill(q);
        start.fauna.fruit_eaten_by_source.fill(q);
        for row in &mut start.fauna.eaten_by_founder_food {
            row.fill(q);
        }
        macro_rules! flora_counts {
            ($($field:ident),+ $(,)?) => { $(start.flora.$field.fill(n);)+ };
        }
        flora_counts!(
            flower_visits,
            seeds_germinated,
            clonal_births,
            seeds_landed,
            seeds_died,
            seeds_lost,
            overtopped
        );
        start.flora.establishments = n;
        start
    }

    #[test]
    fn the_census_prints_lay_refusals_by_lineage_and_gate() {
        let mut held = [[0u64; cubarium_voxel_fauna::LAY_GATES.len()]; Founder::COUNT];
        let mut refused = [0u64; Founder::COUNT];
        let k = Founder::Blind.index();
        held[k] = [1, 2, 3, 4, 5, 6, 8].map(|s| s * u64::from(TICK_HZ));
        refused[k] = 7;
        let mut seek = [cubarium_voxel_fauna::NestSeekTally::default(); Founder::COUNT];
        seek[k] = cubarium_voxel_fauna::NestSeekTally { walk_offs: 9, walk_lays: 10, give_ups: 11 };
        let line = lay_refusal_line(&held, &refused, &seek);
        assert!(line.starts_with("lay refusals"), "{line}");
        let name = Founder::Blind.name();
        assert!(
            line.contains(&format!(
                "{name} surplus=1 interval=2 clutch_wait=3 wall=4 site=5 crowded=6 seeking=8 refused=7 walk_offs=9 walk_lays=10 give_ups=11"
            )),
            "{line}"
        );
        assert!(!line.contains(Founder::Capgnawer.name()), "a lineage held nowhere is left out: {line}");
        let none = [cubarium_voxel_fauna::NestSeekTally::default(); Founder::COUNT];
        let zero = [[0; cubarium_voxel_fauna::LAY_GATES.len()]; Founder::COUNT];
        assert!(lay_refusal_line(&zero, &[0; Founder::COUNT], &none).ends_with("none"));
        // A lineage that only walked off a nest is still listed.
        let mut walked = none;
        walked[k].walk_offs = 1;
        assert!(lay_refusal_line(&zero, &[0; Founder::COUNT], &walked).contains("walk_offs=1"));
    }

    #[test]
    fn loaded_summary_counters_exclude_carried_history() {
        let start = carried_ledgers(1_000, 12.0);
        let total = carried_ledgers(1_003, 12.5);
        let expected = carried_ledgers(3, 0.5);
        assert_eq!(start.fauna(&total.fauna), expected.fauna);
        assert_eq!(start.flora(&total.flora), expected.flora);
        assert!(
            rhythm_lines(&start.fauna(&start.fauna)).is_empty(),
            "a lineage that only lived before load has no session rhythm"
        );
    }

    #[test]
    fn fresh_summary_preserves_ledger_values_and_rhythm_format() {
        let start = SummaryStart::default();
        let mut total = carried_ledgers(7, 0.25);
        total.fauna.introduced_organic_in = 4.0;
        total.flora.fixed_in = 9.0;
        assert_eq!(start.fauna(&total.fauna), total.fauna);
        assert_eq!(start.flora(&total.flora), total.flora);
        let mut l = cubarium_voxel_fauna::FaunaLedger::default();
        let k = Founder::Seedporter.index();
        l.alive_ticks_by_founder[k] = 12;
        l.alive_day_ticks_by_founder[k] = 8;
        l.awake_ticks_by_founder[k] = 7;
        l.awake_day_ticks_by_founder[k] = 6;
        l.rest_bouts_by_founder[k] = 2;
        l.alarm_wakes_by_founder[k] = 1;
        l.swallowed_by_founder[k] = 0.125;
        l.paced_ticks_by_founder[k] = u64::from(TICK_HZ) * 2;
        l.paused_ticks_by_founder[k] = u64::from(TICK_HZ);
        assert_eq!(
            rhythm_lines(&start.fauna(&l)),
            [
                "rhythm: seedporter awake_day=0.750 awake_night=0.250 rest_bouts=2 alarm_wakes=1 swallowed=0.12500 paced_s=2 pause_share=0.500"
            ]
        );
        let previous = carried_ledgers(1_000, 12.0);
        let mut continuation = previous.fauna;
        macro_rules! advance {
            ($($field:ident),+ $(,)?) => { $(continuation.$field[k] += l.$field[k];)+ };
        }
        advance!(alive_ticks_by_founder, alive_day_ticks_by_founder,
            awake_ticks_by_founder, awake_day_ticks_by_founder,
            rest_bouts_by_founder, alarm_wakes_by_founder, swallowed_by_founder,
            paced_ticks_by_founder, paused_ticks_by_founder);
        assert_eq!(rhythm_lines(&previous.fauna(&continuation)), rhythm_lines(&l));
        assert_ne!(rhythm_lines(&continuation), rhythm_lines(&l));
    }

    #[test]
    fn thirst_census_columns_align_and_measure_shortfalls_cured_turf_and_water_4m() {
        use cubarium_voxel::{Config as WorldCfg, Material};
        use cubarium_voxel_fauna::{Actions, Activity, Command as FaunaCmd, FaunaConfig, Food, Scripted, StartingStores};
        use cubarium_voxel_flora::{Command as FloraCmd, FloraConfig, Site, SpeciesConfig};
        use std::collections::BTreeMap;

        let mut world = World::empty(WorldCfg {
            width: 16,
            height: 12,
            depth: 4,
            voxel_m: 1.0,
            seed: 19,
            day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
            ..WorldCfg::default()
        });
        for x in 0..16 {
            for z in 0..4 {
                for y in 1..=2 {
                    if (2..=4).contains(&x) && z <= 2 {
                        // Pre-fill within soil porosity (~0.4) so pore water starts full without spilling free water above.
                        world.apply(WorldCommand::AddWater { x, y, z, volume_m3: 0.35 });
                    }
                    world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                }
            }
        }
        // Pool at x=0, z=1 with 10 mm free water (0.01 m >= 5 mm); thin 3 mm film at x=9, z=1 (< 5 mm).
        world.apply(WorldCommand::AddWater { x: 0, y: 3, z: 1, volume_m3: 0.01 });
        world.apply(WorldCommand::AddWater { x: 9, y: 3, z: 1, volume_m3: 0.003 });

        let mut fcfg = FloraConfig {
            groundcover_field: true,
            groundcover_founder_cover: 0.5,
            plant_slices: 1,
            step_every: 1,
            ..FloraConfig::default()
        };
        fcfg.springturf.wood_max = 1.0;
        fcfg.springturf.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.5)]);
        fcfg.springturf.crown_height_m = [0.25; 2];
        fcfg.springturf.crown_radius_m = [0.5; 2];
        fcfg.springturf.graze_refuge = 0.0;
        fcfg.springturf.defence_per_bite = 0.0;
        fcfg.springturf.maintenance = 0.0;
        fcfg.springturf.senescence = 0.0;
        fcfg.springturf.assimilation = 0.0;
        fcfg.springturf.propagule_rate = 0.0;
        fcfg.springturf.cure_after_s = cubarium_voxel::DT;
        fcfg.springturf.cure_water = 0.65;
        fcfg.springturf.cure_resume_water = 0.75;
        fcfg.springturf.cure_shed = 0.0;
        fcfg.springturf.cure_max_s = 0.0;
        let mut flora = Flora::new(fcfg);
        // Field cell at (3,2,1) sits on wet soil (stays green); cells at (15,2,1), (15,2,2), (8,2,1) sit on dry soil (cure).
        for (x, z) in [(3u32, 1u32), (15, 1), (15, 2), (8, 1)] {
            assert!(flora.apply(&mut world, FloraCmd::SeedOnFace { site: Site { x, y: 2, z }, species: Plant::Springturf, wood: 1.0 }));
        }
        flora.step(&mut world);

        let mut acfg = FaunaConfig::default();
        acfg.wild_thirst.on = true;
        let phys = &mut acfg.founders[Founder::Browser.index()];
        phys.active = Activity::Always;
        phys.core.maintenance_per_s = 0.0;
        phys.gut.s0 = 0.0;
        phys.gut.stomach_k = 0.002;
        phys.gut.bite_per_body_s = 1.0;
        phys.diet = cubarium_voxel_fauna::Diet::only(Food::Foliage);
        let cured_l_per_kg = acfg.wild_thirst.food_water.cured_leaf;
        let mut fauna = Fauna::new(acfg);

        // g1 at x=15,z=1: 1.0 m across wrapped x-seam from 10 mm water at x=0,z=1, feeding on cured turf at (15,2,1).
        assert!(fauna.apply(&world, FaunaCmd::IntroduceFounder {
            x: 15, z: 1, founder: Founder::Browser, stores: StartingStores { body: 1.0, reserve: 0.5 }, heading_rad: 0.0
        }));
        let g1 = fauna.animals().last().unwrap().id;
        assert!(fauna.set_controller(g1, Box::new(Scripted::new(vec![Actions { feed: 1.0, ..Actions::REST }]))));

        // g2 at x=9,z=1: standing on 3 mm film (< 5 mm) and 7 m from x=0 pool; shortfall above seek_days so latch sets.
        assert!(fauna.apply(&world, FaunaCmd::IntroduceFounder {
            x: 9, z: 1, founder: Founder::Browser, stores: StartingStores { body: 1.0, reserve: 0.5 }, heading_rad: 0.0
        }));
        let g2 = fauna.animals().last().unwrap().id;
        assert!(fauna.set_controller(g2, Box::new(Scripted::new(vec![Actions::REST]))));

        // g3 at x=10,z=1: past lethal_days, dies of Desiccation on the step.
        assert!(fauna.apply(&world, FaunaCmd::IntroduceFounder {
            x: 10, z: 1, founder: Founder::Browser, stores: StartingStores { body: 1.0, reserve: 0.5 }, heading_rad: 0.0
        }));
        let g3 = fauna.animals().last().unwrap().id;
        assert!(fauna.set_controller(g3, Box::new(Scripted::new(vec![Actions::REST]))));

        // Non-drinker seedporter at x=1,z=1 (1 m from pool, ignored by drinkers_near_water_4m).
        assert!(fauna.apply(&world, FaunaCmd::IntroduceFounder {
            x: 1, z: 1, founder: Founder::Seedporter, stores: StartingStores { body: 1.0, reserve: 0.5 }, heading_rad: 0.0
        }));

        let need1 = cubarium_voxel_fauna::wild_thirst::body_need_m3_per_day(fauna.config(), fauna.view().animal(g1).unwrap());
        let need2 = cubarium_voxel_fauna::wild_thirst::body_need_m3_per_day(fauna.config(), fauna.view().animal(g2).unwrap());
        let need3 = cubarium_voxel_fauna::wild_thirst::body_need_m3_per_day(fauna.config(), fauna.view().animal(g3).unwrap());
        fauna.body_mut(g1).thirst_m3 = 0.2 * need1;
        fauna.body_mut(g2).thirst_m3 = 1.2 * need2;
        fauna.body_mut(g3).thirst_m3 = 3.0 * need3;

        let bi = Founder::Browser.index();
        for _ in 0..=Founder::Browser.manifest().cadence_ticks() {
            fauna.step_with(&world, &mut flora, 1);
            if fauna.view().ledger.bites_by_founder[bi] > 0 {
                break;
            }
        }
        let swallowed_kg = fauna.view().animal(g1).unwrap().stomach.pools[Food::Foliage.index()].organic;
        assert!(swallowed_kg > 0.0, "g1 took a cured stand bite");
        let d1 = cubarium_voxel_fauna::wild_thirst::days(fauna.config(), fauna.view().animal(g1).unwrap());
        let d2 = cubarium_voxel_fauna::wild_thirst::days(fauna.config(), fauna.view().animal(g2).unwrap());

        let mut sim = Sim::ambient(world, flora, fauna, SimConfig::experiment());
        let colony_run = colony_manager::Driver::from_args(&[], &mut sim, 0, false);
        let lj = LjChain::new(&sim);
        let laying = sim.fauna_mut().sample_larva_laying();
        let hdr = header_line(sim.fauna().config());
        let cols: Vec<&str> = hdr.split(',').collect();
        let cells = row_cells(0, &sim, 1.0, MEADOW_PATCH_MIN_FACES, &colony_run, &lj, laying);
        assert_eq!(cols.len(), cells.len(), "header and row column counts must match");

        let json_pos = cols.iter().position(|&c| c == "water_ledger_json").expect("json col");
        let map: BTreeMap<&str, &str> = cols.iter().copied().zip(cells.iter().map(String::as_str)).collect();
        for col in [
            "water_from_food_m3_frondgrazer", "water_drunk_m3_frondgrazer", "thirst_deaths_frondgrazer",
            "thirst_mean_days_frondgrazer", "thirst_max_days_frondgrazer", "drinking_frondgrazer",
            "cured_leaf_eaten_kg_frondgrazer", "springturf_cured_share", "drinkers_near_water_4m",
        ] {
            let pos = cols.iter().position(|&c| c == col).unwrap_or_else(|| panic!("missing {col}"));
            assert!(pos < json_pos, "{col} must precede water_ledger_json so pyramid_tool reads it");
        }
        assert!(!map.contains_key("water_drunk_m3_seedporter"), "non-drinker has no thirst columns");
        assert_eq!(map["water_from_food_m3_frondgrazer"], format!("{:.6}", swallowed_kg * cured_l_per_kg / 1000.0));
        assert_eq!(map["water_drunk_m3_frondgrazer"], "0.000000");
        assert_eq!(map["thirst_deaths_frondgrazer"], "1");
        assert_eq!(map["thirst_mean_days_frondgrazer"], format!("{:.4}", 0.5 * (d1 + d2)));
        assert_eq!(map["thirst_max_days_frondgrazer"], format!("{:.4}", d1.max(d2)));
        assert_eq!(map["drinking_frondgrazer"], "1");
        assert_eq!(map["cured_leaf_eaten_kg_frondgrazer"], format!("{swallowed_kg:.6}"));
        // Loftstrider has 0 living bodies: mean and max shortfall are empty, not 0.
        assert_eq!(map["thirst_mean_days_loftstrider"], "");
        assert_eq!(map["thirst_max_days_loftstrider"], "");
        // 3 dry cells cured out of 4 cells (~0.75, exact face-weighted CoverTotals share).
        let t = sim.flora().view().field.totals(Plant::Springturf);
        let want_share = t.cured_faces / t.faces;
        assert!((want_share - 0.75).abs() < 1e-3, "want ~0.75 cured share, got {want_share}");
        assert_eq!(map["springturf_cured_share"], format!("{want_share:.4}"));
        // Only g1 (at x=15, 1 m across wrapped seam from 10 mm water at x=0) counts.
        assert_eq!(map["drinkers_near_water_4m"], "1");
    }

    /// CENSUS-PLUS: a known meal books its dry kg under its food, its host and its lineage
    /// (after the spill), and known deaths book their causes, thirst apart from drying out.
    #[test]
    fn census_plus_books_a_known_meal_and_known_deaths_by_lineage() {
        use cubarium_voxel::{Config as WorldCfg, Material};
        use cubarium_voxel_fauna::{Actions, Activity, Command as FaunaCmd, FaunaConfig, Food, Scripted, StartingStores};
        use cubarium_voxel_flora::{Command as FloraCmd, FloraConfig, Site, SpeciesConfig};
        use std::collections::BTreeMap;

        let mut world = World::empty(WorldCfg {
            width: 16,
            height: 12,
            depth: 4,
            voxel_m: 1.0,
            seed: 29,
            day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
            ..WorldCfg::default()
        });
        for x in 0..16 {
            for z in 0..4 {
                for y in 1..=2 {
                    world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                }
            }
        }
        let mut fcfg = FloraConfig { groundcover_field: true, groundcover_founder_cover: 0.5, plant_slices: 1, step_every: 1, ..FloraConfig::default() };
        fcfg.springturf.wood_max = 1.0;
        fcfg.springturf.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.5)]);
        fcfg.springturf.crown_height_m = [0.25; 2];
        fcfg.springturf.crown_radius_m = [0.5; 2];
        fcfg.springturf.graze_refuge = 0.0;
        fcfg.springturf.defence_per_bite = 0.0;
        fcfg.springturf.maintenance = 0.0;
        fcfg.springturf.senescence = 0.0;
        fcfg.springturf.assimilation = 0.0;
        fcfg.springturf.propagule_rate = 0.0;
        let mut flora = Flora::new(fcfg);
        assert!(flora.apply(&mut world, FloraCmd::SeedOnFace { site: Site { x: 3, y: 2, z: 1 }, species: Plant::Springturf, wood: 1.0 }));
        flora.step(&mut world);

        let mut acfg = FaunaConfig::default();
        acfg.wild_thirst.on = true;
        let spill = 0.25;
        let phys = &mut acfg.founders[Founder::Browser.index()];
        phys.active = Activity::Always;
        phys.core.maintenance_per_s = 0.0;
        phys.gut.s0 = 0.0;
        phys.gut.stomach_k = 0.002;
        phys.gut.bite_per_body_s = 1.0;
        phys.bite_spill_fraction = spill;
        phys.diet = cubarium_voxel_fauna::Diet::only(Food::Foliage);
        let mut fauna = Fauna::new(acfg);
        let introduce = |fauna: &mut Fauna, x: i64, founder: Founder, actions: Actions| {
            assert!(fauna.apply(&world, FaunaCmd::IntroduceFounder {
                x, z: 1, founder, stores: StartingStores { body: 1.0, reserve: 0.5 }, heading_rad: 0.0
            }));
            let id = fauna.animals().last().unwrap().id;
            assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![actions]))));
            id
        };
        // The eater stands on the turf; the old one is past its lifespan; the thirsty one is
        // three days of its need short (past the wild drinker's lethal shortfall).
        let eater = introduce(&mut fauna, 3, Founder::Browser, Actions { feed: 1.0, ..Actions::REST });
        let old = introduce(&mut fauna, 10, Founder::Browser, Actions::REST);
        let thirsty = introduce(&mut fauna, 13, Founder::Browser, Actions::REST);
        fauna.body_mut(old).lifespan_ticks = 1;
        fauna.body_mut(old).age_ticks = 2;
        let need = cubarium_voxel_fauna::wild_thirst::body_need_m3_per_day(fauna.config(), fauna.view().animal(thirsty).unwrap());
        fauna.body_mut(thirsty).thirst_m3 = 3.0 * need;

        let bi = Founder::Browser.index();
        for _ in 0..=Founder::Browser.manifest().cadence_ticks() {
            fauna.step_with(&world, &mut flora, 1);
            if fauna.view().ledger.bites_by_founder[bi] > 0 {
                break;
            }
        }
        assert_eq!(fauna.view().ledger.bites_by_founder[bi], 1, "fixture: one bite");
        let swallowed = fauna.view().animal(eater).unwrap().stomach.pools[Food::Foliage.index()].organic;
        let bitten = fauna.view().ledger.eaten_by_founder_food[bi][Food::Foliage.index()];
        assert!(swallowed > 0.0, "fixture: the eater swallowed leaf");
        assert!((swallowed - bitten * (1.0 - spill)).abs() <= 1e-12 * bitten, "fixture: the spill took its share");
        let young_want = fauna
            .view()
            .animals
            .iter()
            .filter(|b| b.founder == Some(Founder::Browser) && b.body < fauna.config().founder(Founder::Browser).core.birth_body)
            .count();

        let mut sim = Sim::ambient(world, flora, fauna, SimConfig::experiment());
        let colony_run = colony_manager::Driver::from_args(&[], &mut sim, 0, false);
        let lj = LjChain::new(&sim);
        let laying = sim.fauna_mut().sample_larva_laying();
        let hdr = header_line(sim.fauna().config());
        let cols: Vec<&str> = hdr.split(',').collect();
        let cells = row_cells(0, &sim, 1.0, MEADOW_PATCH_MIN_FACES, &colony_run, &lj, laying);
        assert_eq!(cols.len(), cells.len(), "header and row column counts must match");
        let map: BTreeMap<&str, &str> = cols.iter().copied().zip(cells.iter().map(String::as_str)).collect();
        let kg = |x: f64| format!("{x:.6}");

        // The meal: its swallowed kg under foliage and the field host, nowhere else.
        assert_eq!(map["ate_foliage_frondgrazer"], kg(swallowed));
        assert_eq!(map["ate_leaf_field_frondgrazer"], kg(swallowed));
        assert_eq!(map["ate_leaf_stand_frondgrazer"], kg(0.0));
        assert_eq!(map["ate_kill_frondgrazer"], kg(0.0));
        for food in Food::ALL.into_iter().filter(|f| *f != Food::Foliage) {
            assert_eq!(map[format!("ate_{}_frondgrazer", food.name()).as_str()], kg(0.0), "{}", food.name());
        }
        assert_eq!(map["ate_foliage_seedporter"], kg(0.0), "another lineage ate nothing");
        // The deaths: one of age, one of thirst (desiccated, and not dried out).
        assert_eq!(map["died_aged_frondgrazer"], "1");
        assert_eq!(map["died_desiccated_frondgrazer"], "1");
        assert_eq!(map["died_thirst_frondgrazer"], "1");
        assert_eq!(map["died_dried_frondgrazer"], "0");
        for cause in ["starved", "drowned", "removed", "fell", "groomed", "killed"] {
            assert_eq!(map[format!("died_{cause}_frondgrazer").as_str()], "0", "{cause}");
        }
        assert_eq!(map["died_aged_seedporter"], "0");
        // No births; the eater alone is left, young or not by its size.
        assert_eq!(map["born_frondgrazer"], "0");
        assert_eq!(map["born_live_frondgrazer"], "0");
        assert_eq!(map["founders_frondgrazer"], "1");
        assert_eq!(map["young_frondgrazer"], young_want.to_string());
    }

    #[test]
    fn deep_lake_surface_counts_within_4m_while_deep_buried_pool_does_not() {
        use cubarium_voxel::{Config as WorldCfg, Material};
        use cubarium_voxel_fauna::Pose;

        let mut world = World::empty(WorldCfg {
            width: 12,
            height: 16,
            depth: 3,
            voxel_m: 1.0,
            seed: 23,
            ..WorldCfg::default()
        });
        // Deep lake floor at y=2 (floor_m = 3.0 m), filled 6.0 m deep up to y_m = 9.0 m at (4, z=1).
        world.apply(WorldCommand::SetMaterial { x: 4, y: 2, z: 1, material: Material::Rock });
        for y in 3..=8 {
            world.apply(WorldCommand::AddWater { x: 4, y, z: 1, volume_m3: 1.0 });
        }
        // Shore bank beside it at x=5, top y=8 (pose.y_m = 9.0 m): floor is 6 m below, surface is 1 m away.
        let bank_pose = Pose { x: 5.5, z: 1.5, heading_rad: 0.0, y_m: 9.0 };
        assert!(body_near_free_water(&world.view(), bank_pose, 4.0, 0.005));

        // High cliff at x=5, y_m = 14.0 m (5.0 m above the 9.0 m water surface -> > 4.0 m).
        let cliff_pose = Pose { x: 4.5, z: 1.5, heading_rad: 0.0, y_m: 14.0 };
        assert!(!body_near_free_water(&world.view(), cliff_pose, 4.0, 0.005));
    }
}

// VH-FEED diagnostics only: dependent pups standing on their pack's recorded kill face.
// Visit onsets and positive stomach changes use every tick; no rule reads these records.
struct PupFeeds {
    out: std::io::BufWriter<std::fs::File>,
    before: std::collections::BTreeMap<u64, f64>,
    at: std::collections::BTreeMap<u64, cubarium_voxel_flora::Site>,
    minute: std::collections::BTreeMap<u64, (u64, f64)>,
}

impl PupFeeds {
    fn new(dir: &str, sim: &Sim) -> Self {
        use std::io::Write;
        let path = std::path::Path::new(dir).join("pup_feeds.csv");
        // Each process is a separate A/B stage; a resumed process appends its own segment.
        let header = !path.exists();
        let mut out = std::io::BufWriter::new(std::fs::OpenOptions::new().create(true).append(true).open(path).expect("pup feeds"));
        if header { writeln!(out, "minute,pup,pack,visit,intake_carrion").unwrap(); }
        let mut result = Self { out, before: Default::default(), at: Default::default(), minute: Default::default() };
        result.before(sim);
        result
    }
    fn before(&mut self, sim: &Sim) {
        self.before.clear();
        for a in sim.fauna().view().animals {
            if cubarium_voxel_fauna::social::dependent(sim.fauna().config(), a) {
                self.before.insert(a.id, a.stomach.pools[cubarium_voxel_fauna::Food::Carrion.index()].organic);
            }
        }
    }
    fn after(&mut self, sim: &Sim, tick: u64) {
        use std::io::Write;
        let fauna = sim.fauna();
        let mut here = std::collections::BTreeMap::new();
        for a in fauna.view().animals {
            if !cubarium_voxel_fauna::social::dependent(fauna.config(), a) { continue; }
            let kill = fauna.hound(a.id).and_then(|h| h.carcass)
                .or_else(|| a.mother.and_then(|id| fauna.hound(id)).and_then(|h| h.carcass))
                .and_then(|id| fauna.view().remains.iter().find(|r| r.id == id).map(|r| r.site));
            let at = kill == Some(a.site);
            let visit = at && self.at.get(&a.id) != Some(&a.site);
            if at { here.insert(a.id, a.site); }
            let stomach = a.stomach.pools[cubarium_voxel_fauna::Food::Carrion.index()].organic;
            let intake = self.before.get(&a.id).map_or(0.0, |old| (stomach - old).max(0.0));
            if visit || intake > 0.0 {
                let row = self.minute.entry(a.id).or_default();
                row.0 += u64::from(visit);
                row.1 += intake;
            }
        }
        self.at = here;
        if tick % TICKS_PER_MIN == 0 {
            let groups = cubarium_voxel_fauna::social::groups(fauna);
            for (id, (visits, intake)) in std::mem::take(&mut self.minute) {
                let group = groups.group_of(id).map_or(String::new(), |g| g.to_string());
                writeln!(self.out, "{:.6},{id},{group},{visits},{intake:.9}", tick as f64 / TICKS_PER_MIN as f64).unwrap();
            }
            self.out.flush().unwrap();
        }
    }
}
