Run `python3 scripts/render-bench/submit.py --out /absolute/private/output`.
It submits and returns immediately. Keep this worktree at the submitted commit until DONE/FAILED.
The CPU prebuild installs the release extension only into this worktree's game/bin,
imports with a bounded headless Godot, and copies the source save into private XDG data.
The timing phase reserves the 5090 exclusively, pins the simulation to one L3 via
run-study.py, and runs the real main scene under hidden.sh (Xvfb), starting at 160x90.
It loads World 5 (autosave), uses speed 1, and orbits at 12 degrees/second. Four windows,
in order: dry_still (60 s, after `weather clear`), dry_orbit (30 s), rain_orbit (60 s,
after `weather downpour`) and flood_orbit (60 s, after `r 2621.44`).
The whole Godot run is bounded by timeout 600; it is a single uninterrupted run.

Why four: the SIM-10X probe (design/7_Research/sim-order-of-magnitude-2026-10-31.md §6)
found the old windows mislabelled. World 5 was saved mid-downpour, so the "dry" windows
were raining; and the old rain window's `r 2621.44` is one pulse over every sky cell,
about 10 cm of standing water on every column, which costs 253 ms a tick at first
(easing to 117) and drowns most stands, while a real steady downpour costs almost
nothing on the tick (71.5 ms against 71-74 dry). So the dry windows now end the saved
event first (`weather clear`; cloud rain is not stopped), rain_orbit is a real storm
(`weather downpour`), and the old pulse is kept last as flood_orbit, a stress window
comparable with earlier runs' rain_orbit; it goes last because the run cannot undo it.
Each window records its console command and the weather (`rain` mode, `rain_mm_per_h`,
the running `event`, snapshot `tick`) at its start and end, from the session's
`environment` query, so a natural event or cloud rain that starts in a dry window shows.

summary.json contains `flood_m3` (was `rain_m3`), each window's command and
weather_start/weather_end, rates for world uploads, camera pictures and ticks (target 20),
individual pack p50/max, presenter wait mean/max, fallback/full-upload/remesh counts,
window step/feed means, per-pass GPU means, and the longest upload-submit gap,
including the gaps at each window's edges. frames.jsonl and game.log are the inputs;
windows.json carries exact phase boundaries. DONE means success; FAILED describes a blocker.
Maxima exposed in frame logs are lifetime maxima. Per-window maxima use individual
RENDER_METER events. whole_paths counts FreeSubmit.tiles == None; mesh_all_reclasses
also catches the region-cap fallback when it consumes MeshStale::All.
Pack laps are opt-in with CUBARIUM_PACK_LAPS=1 (the driver sets it): every pack's RENDER_METER
event carries its phases, and summary.json has each window's `pack_phases_ms_p50`. RB-PACK also
added `world_versions_s` (packets the presenter adopted a second: world states shown) and
`installed_chunks` (chunks installed from packets; `remeshed_chunks` counts presenter remeshes,
always 0 since the split).
