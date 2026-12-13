# Comparing simulation ticks on one saved world

One labd job builds each commit from `git archive` in release and runs the same grown world on
each. For each commit and weather condition, it reports ticks per second, the tick's p50, p95,
p99 and maximum, the first tick after loading, and the mean time of every phase.

```sh
scripts/sim-bench/submit.py --base 7b4a31dba --tip ad715ae06          # prepares and submits
scripts/sim-bench/submit.py --base A --tip B --tip C --no-submit       # prepare without submitting
```

The probe can override the config stored in the fixture before its first warm tick.
The examples use commit refs `BASE_REF` and `TIP_REF`. The latter includes knob support.

```sh
python3 scripts/sim-bench/submit.py --base "$BASE_REF" --tip "$TIP_REF" --set world.water_sleep.still_head_cells=4e-4
python3 scripts/sim-bench/submit.py --base "$TIP_REF" --tip "$TIP_REF" --base-set flora.plant_slices=1 --set flora.plant_slices=20
```

Repeat `--set KNOB=VALUE` for edits shared by all tip arms and `--base-set KNOB=VALUE`
for edits shared by both base passes per condition. `--tip-set N:KNOB=VALUE` adds an edit to
tip N's arms only (tips count from 1, after the shared `--set`), so one commit given as two tips
times two configurations. `--tip-save DIR` makes every tip arm load a second save with its own
`SHA256SUMS`, checked like the fixture. The base arms keep `--save`. Here both tip configurations
use a second copy with the ground cover in the field.

```sh
python3 scripts/sim-bench/submit.py --rain dry --base main --tip main --tip main \
    --tip-save DIR --tip-set 2:flora.step_every=120 --tip-set 2:flora.plant_slices=120
```

`--no-submit` writes the spec and prints the planned probe command for each arm. Each distinct
commit builds once.

Both probes take repeated `set=KNOB=VALUE` arguments in order. Use registry names from
`design/parameters.md` (`world.` is optional for world knobs). Flora values use the
registry's authored units. World overrides cover the running water solver's rates,
cadence, sleep, pipes and flow thresholds. World geometry, terrain, soil layout,
weather, stored budgets, the backend, plant voxel size and animal founding parameters
are refused. The timing probe writes applied values to its start and summary JSON
records, and both probes print the old and new values to stderr.

Outputs: `<main checkout>/runs/sim-bench/<stamp>-<base8>-<tip8>/run/`: `table.txt` (read this),
`summary.txt`, `table.tsv`, `phases.tsv` (every phase in tick order, per arm), `arms/<arm>.jsonl` (the probe's
windows), `build-<sha>.log`, `host.json`, `manifest.json`, `arms.json`; marker `SIM_BENCH_DONE` or
`SIM_BENCH_FAILED` (with the reason). `prep/` holds what was staged; `spec.json` the job.

## Timing the plants and animals as the game runs them, without a card

```sh
scripts/sim-bench/submit.py --in-place --base main --tip TIP_REF
scripts/sim-bench/submit.py --in-place --fine --base main --tip TIP_REF     # a profile, one record a tick
```

With GPU water the game runs the whole plant and animal leg alone on the schedule's thread, between
the water's submit and its readback. The ordinary CPU bench does not: there the CPU water runs beside
that leg, both pools on the same cores, and takes longer than the leg, so it hides what a change to
plants or animals gives the game. `--in-place` sets `CUBARIUM_OVERLAP_INPLACE=1` in every arm: the
leg runs first, alone, then the CPU water. The table gains a `no_water` column and row, the mean less
`WaterLeg`: read that one. It came within 0.6 ms of the 5090's mean less its own water leg on
`672fa2f46` (27.57 against 27.09 ms at plant period 40, 20.72 against 20.15 at 120).

A world just loaded is cold: the world's sky memo fills as faces are asked and is emptied by a load
and by any terrain change. After `--warm 120` the tick read about 1.6 ms longer at plant period 40
than after `--warm 2400` on the same commit. A short warm is fine for old against new; for a figure
against a budget, warm for 2,400 ticks.

`--fine` adds `fine=1 per_tick=1` to every arm: the fine clocks, and one `tick` record a tick in
`arms/<arm>.jsonl` (`phases_ms`, `spots_ms`, `counts`). The spots named `tl.*` are the leg's stages
in tick order. Fine clocks cost time in every arm alike, so compare arms of one job only.

## Timing the GPU water route

```sh
scripts/sim-bench/submit.py --water gpu --base main --tip main
```

The job builds each commit's own probe, checks each binary for two measured ticks on the
shared 5090 lane, then takes the exclusive timing phase once for all dry and rainy arms.
Each arm uses one L3 group and defaults to 10 sim threads on the desktop (`--threads N` sets the
sim threads); the job asks labd for the sim threads + 2, 12 by default, on one L3 group, which fits
beside ordinary desktop load (14 left it waiting for outside load to drop). The host CPU
is shared. Read the two base timings and the load averages in `arms.json` together.

The GPU route requires GPU-LEG clocks. An incomplete arm, a CPU fallback on any measured
tick, or a device other than the requested card fails the run. The table reports the full WaterLeg,
device time, readback wait and each measured water CPU phase. Device time overlaps biology.
Use `--no-submit` to inspect the spec and the exact arm commands, including knob overrides.

On another host's card: `--water gpu --host vesper` runs on that host's labd lane (`"3080ti"`,
config/lab/hosts.toml `gpu_lanes`) as one job that owns the host's threads, like the CPU bench: a
shared lane task declaring `--vram-gb` (default 6) that labd admits while that plus 3 GiB is free,
so it is not exclusive the way the 5090's timing phase is. The runner fails unless labd set the lane's
`CUBARIUM_GPU` and selector and every arm reports that card. A host with no lane needs
`--remote-gpu CARD:DEVICE` (outside labd's GPU guard); naming it for a host with a lane is refused.
A basic-renders lane (eidolon's `"5600xt"`, labd's `BASIC_GPU_LANES`) is refused: `--water gpu --host
eidolon` stops with an error, with or without `--remote-gpu`. `--water cpu` on eidolon is unchanged.

On the MacBook: `--water cpu --host space-puter` builds the probe there (labd's toolchain, the macOS
SDK environment, no release debug info) and runs every arm **unpinned** (macOS has no CPU affinity:
no run-study slot; `table.txt` says "no CPU pinning (macOS)") at the host's 8 threads, with the job's
memory capped at the host's `max_mem_gb`. Its numbers are a macOS reference, not comparable with a
pinned Linux run's. `--water gpu --host space-puter` is refused: the renderer and the water need Metal
work first.

## What it runs

- **Probe:** `crates/cubarium/examples/gpu_water_probe.rs` (GPU-WATER-D's, extended here with
  per-tick percentiles, the first ticks after the load and the phase order). It loads the save the
  way the app does (`prepare_loaded`, `ready_sim`), and times phases with `cubarium_voxel::profile`
  (always on in the `cubarium` crate). A commit whose own probe lacks `tick_ms` (any commit before
  SIM-BENCH) builds with `probe-before-water-cpu.rs` and its own simulation. `manifest.json`
  records which probe ran.
- **Arms**, one at a time: per condition base, each tip, base again (the two base runs show the
  noise; `table.txt` sets every tip against their mean with their spread beside it). Each arm runs
  through `scripts/run-study.py --slot 0` (one L3 group), warm 400 ticks, then 1200 measured ticks in
  windows of 200: 30 turns of the 40-tick plant clock and 6 of the 200-tick clocks.
- The default CPU run uses eight workers on one 12-thread L3 group. On Linux the app can
  also reserve physical cores for its presenter. Record that placement when comparing a
  session with the standalone probe.
- CPU runs use `backend=cpu` and `CUBARIUM_WATER_GPU=off`. The runner checks the configured
  worker count, backend and number of measured CPU and GPU steps. Headless runs can use
  either water backend. Compare timings within the same host, placement and backend.
  Eidolon's RX 5600 XT [passed a small GPU water check](../../design/handoffs/gpu-water-d-device-2026-11-02.md#the-amd-data-point-eidolon-navi-10-radv).
  Its [labd lane](../../config/lab/hosts.toml#L133) is for basic renders only.
- **Conditions:** `dry` holds rain off; `steady` forces a downpour from the first warm tick (keeping
  the atmosphere stocked under a closed water budget). The downpour is a transient: wet cells grow
  through the window; compare windows in the JSONL when it matters.
- The default input is `runs/sim-bench/fixtures/day12-midday-146401/` in the main checkout,
  a copy of `/build/scratch/GROWN-104/day12-midday` (512 × 256 × 512, world 30, flora 49,
  fauna 104). The SHA-256 of its `SHA256SUMS` is
  `de292831ca308b54a08cfb518a2307b9c45161c90df897e70e4bee9b0dc71f33`.
  The fixture lives outside Git. Supply `--save DIR` to use another checked copy containing
  `meta.json` and `SHA256SUMS`. For older builds that read flora 46 and fauna 98, the old
  input was `runs/sim-bench/fixtures/world5-162129/`. Check all three layers before choosing
  a fixture. The runner verifies its checksums before building and after the last arm.
- The manifest records each release probe's SHA-256. Distinct commits must produce distinct
  binaries. Comparing settings on the same commit uses one build.

## Where it runs, and why there

labd places by needs, and it has no CPU "quiet host" need: `timing` in a command spec is the
5090's exclusive GPU phase (`labkit/kinds/command.py`), `same_host` only keeps a job's tasks
together. The desktop is Wrysk's loaded machine, so the spec names `hosts = ["eidolon"]` (the rare
explicit pin) and charges all 24 threads, so labd places nothing beside it there; labd also counts
load it does not own, so the job starts only when eidolon is otherwise idle. It runs under labd's
toolchain there (`needs = ["rust"]`: the desktop's rustc, never the host's own) and builds at
`-j 12` into a target under the job dir, deleted at the end (so every job builds cold: about 10 min
a commit). Tasks run at SCHED_IDLE / nice 19 as every labd task; with the host otherwise idle that
costs nothing, but any outside process would win the CPU, so read `host.json`'s load averages.

## Older commits
A commit whose own `gpu_water_probe.rs` does not report `tick_ms` (anything before SIM-BENCH, 0d49a9a31)
gets `scripts/sim-bench/probe-before-water-cpu.rs` put in its place for the build. That copy is written
against the water API from before WATER-CPU (dc2fce4a0); the one commit that has the new API and no
`tick_ms` is dc2fce4a0 itself, which therefore cannot be a base or a tip.

An arm with overrides requires its commit's own knob-capable probe. Preparation
fails if that probe predates `set=` support. This keeps each override on a build
that has the matching config and registry APIs. Arms using the saved values can
still use older probes and the existing overlay.
