Run `python3 scripts/render-bench/submit.py --out /absolute/private/output`.
It submits and returns immediately. Keep this worktree at the submitted commit until DONE/FAILED.
The CPU prebuild installs the release extension only into this worktree's game/bin,
imports with a bounded headless Godot, and copies the source save into private XDG data.
The timing phase reserves the 5090 exclusively, pins the simulation to one L3 via
run-study.py, and runs the real main scene under hidden.sh (Xvfb), starting at 160x90.
It loads World 5 (autosave), uses speed 1, measures 60 seconds still and 30 seconds
orbiting at 12 degrees/second, sends `r 2621.44`, then orbits for 60 seconds.
The whole Godot run is bounded by timeout 600; it is a single uninterrupted run.

summary.json contains rates for world uploads, camera pictures and ticks (target 20),
individual pack p50/max, presenter wait mean/max, fallback/full-upload/remesh counts,
window step/feed means, per-pass GPU means, and the longest upload-submit gap,
including the gaps at each window's edges. frames.jsonl and game.log are the inputs;
windows.json carries exact phase boundaries. DONE means success; FAILED describes a blocker.
Maxima exposed in frame logs are lifetime maxima. Per-window maxima use individual
RENDER_METER events. whole_paths counts FreeSubmit.tiles == None; mesh_all_reclasses
also catches the region-cap fallback when it consumes MeshStale::All.
Pack laps are opt-in with CUBARIUM_PACK_LAPS=1, logging the latest pack every ten packs.
