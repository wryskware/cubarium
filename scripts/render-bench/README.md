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
The renderer finishes `camera_pictures_s` pictures per second. Godot runs
`display_frames_s` display frames and accepts `fresh_pictures_s` new pictures.
`camera_frame_gpu_ms_p50` measures the camera alone. `gpu_work_ms_per_picture`
divides all measured GPU work for the camera and world by the number of timed
camera pictures, including world updates between pictures. Each pass mean uses
its own submission count. A missing counter leaves the corresponding result blank.

Maxima exposed in frame logs are lifetime maxima. Per-window maxima use individual
RENDER_METER events. whole_paths counts FreeSubmit.tiles == None; mesh_all_reclasses
also catches the region-cap fallback when it consumes MeshStale::All.
Pack laps are opt-in with CUBARIUM_PACK_LAPS=1 (the driver sets it): every pack's RENDER_METER
event carries its phases, and summary.json has each window's `pack_phases_ms_p50`. RB-PACK also
added `world_versions_s` (packets the presenter adopted a second: world states shown) and
`installed_chunks` (chunks installed from packets; `remeshed_chunks` counts presenter remeshes,
always 0 since the split).

STEP3-MEASURE (2026-11-27). `step3-measure-world5.py` (specs `step3-measure-world5.json`, and
`-short.json` with every window at a tenth and 640x360) builds main before render step 3
(5204b0cf7) and after it (e8c59e2d0) from `git archive` into the job's own trees, applies the
same three hooks to both (a `free_frame`, `vram` and `tick` RENDER_METER event, printed only
under CUBARIUM_FRAME_LOG), runs this driver against each tree (`--root`) and then hosted_vram
for each; `paired.json` sets them side by side. A counter a revision lacks is null and named in
`counters_absent`. `display_frame_ms_*` is the Godot loop on the hidden Xvfb display, which at
4K ran about 7 frames a second in every app run so far: camera pictures are the presenter's
frames, not the hidden display's. `step3-film.py` (spec `step3-film.json`) is the far-zoom A/B
(`[light] shade_cap_plants_under_px` in a private config copy) and the films, through
`crates/cubarium/examples/step3_film.rs` on the hosted path. CAVE-FILM (2026-11-27): the cave
film is step3_film's `cave` scene, a camera it finds inside a roofed glowcap cave from the world
(eye in the air under the roof, the focus in clear sight, at every yaw of a 14 degree sway) with
the app's terrain lift turned off for that scene only, since the lift puts the eye above the
roof; the films' labels are 64 px, wrapped to their panel, in a band that grows to hold them.
Refilm everything with `lab submit scripts/render-bench/step3-film.json`, or one film with
`STEP3_FILM_DIR=DIR python3 scripts/render-bench/step3-film.py run OUT --only cave-lit-sway`.

APP-STALL-2 (2026-11-27). `app-stall-2-world5.json` is the same paired bench for main before
step 3 (5204b0cf7) against the app-stall branch (190edc57e): the script takes its revisions
from STEP3_BASE and STEP3_TIP, and leaves alone a hook whose event a revision already prints.

FRAME-TAILS (2026-11-27). `frame-tails-world5.json` is the same paired bench for main before
step 3 (5204b0cf7) against the frame-tails branch, whose plant revisions are built in steps
held to a frame budget (`plant_revision.rs`).

STEP4-MEASURE (2026-11-29). `step4-light-world5.py` (spec `step4-light-world5.json`) is the
step 3 lighting bench on one revision (HEAD at submit, built from `git archive`), four arms on
the `hosted_vram` camera at 4K: `lit`, `no_shadow` (`[light] shadows = false`), `no_ao`
(`[light] ao = 0.0`, which compiles the crease out) and `terrain_sun` (`--sun terrain`, the
timing-only `SunPath::HardwareTerrain`). Each arm's `LIGHT_FRAME` line (`hosted_vram
--light-frame`) has the free passes' mean GPU ms (the plant pass split into vis, cull, plan,
jobs and shade) and one counted frame (`Hosted::free_count_next`) taken after the timed ones.
`reduce` writes `light.json`: each arm, its ratios, and lit minus each arm by pass. It refuses
a sun arm whose counted frame marched (the hardware sun arrives late: settles are 60-90 s).
Submit with `lab submit scripts/render-bench/step4-light-world5.json`.
