#!/usr/bin/env bash
# STEP3-ENCODE: the encoder probe on World 5, the sparse walk against the full walk, on one
# quiet host: spread plant steps and whole plant steps, each arm once. The full walk
# (`--full-walk`) is the encoder as on main 94f83d3c8 but for the sparse walk's bookkeeping
# (the lockstep check, `--check-encode`, shows the two send the same packets).
# Usage: run.sh OUT_DIR   (cwd: the repository; the probe built in release).
set -euo pipefail
out=${1:?out dir}
mkdir -p "$out"
probe=target/release/examples/render_feed_encode
save=/home/wrysk/wryskware/cubarium/runs/saves/world5-67153
export CUBARIUM_PACK_LAPS=1
for mode in spread whole; do
  for arm in full sparse; do
    args=(--save "$save" --vine-tiles --threads 10 --dry 85 --rain 20 --csv "$out/$mode-$arm.csv")
    [[ $mode == whole ]] && args+=(--whole-steps)
    [[ $arm == full ]] && args+=(--full-walk)
    uptime > "$out/$mode-$arm.load"
    "$probe" "${args[@]}" > "$out/$mode-$arm.out" 2> "$out/$mode-$arm.err"
  done
done
# One lockstep check of the sparse walk against the full walk, spread steps.
"$probe" --save "$save" --vine-tiles --threads 10 --dry 100 --rain 40 --check-flora --check-encode \
  --csv "$out/check.csv" > "$out/check.out" 2> "$out/check.err"
touch "$out/DONE"
