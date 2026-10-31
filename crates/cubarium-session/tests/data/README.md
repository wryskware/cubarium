# Test data

- `map-9187b737/`: a 16x8x6 flat map (`map.json`, `terrain.bin`, `water.bin`) written by commit
  9187b737 (before c0332303 added `map_editor.hose_reach_m`) with that commit's
  `cubarium_voxel::map::save_map`: water intent with one hose pour, live water from one
  `AddWater` and three ticks, and an authored population intent (one plant). Written by
  `write_compat_map_9187b737.rs`, run as an example of `cubarium-voxel-sim` in a detached
  worktree of 9187b737: `cargo run -p cubarium-voxel-sim --example write_compat_map -- <dir>`.
  Never regenerate it with newer code: it stands for maps saved by older builds
  (`tests/it/map_compat_indep.rs`).
