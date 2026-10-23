#!/usr/bin/env bash
# FOUNDING-FAST-B (d): headless stills of the founded worlds, the stepped pre-roll against the
# direct one: 512² seed 1 (terrarium-512.toml) and the wide strip seed 1, each founded and saved
# at tick 0 (FWC_FOUND_TICKS=0) and drawn by free_water_capture (the app's free-camera look,
# never a window). sheet.py lays them side by side with labels in header bands.
set -uo pipefail
bin="$1"; lab_out="$2"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="${R_OUT:-/home/wrysk/wryskware/cubarium/art/gen/runs/founding-fast-b-2026-10-23}"
mkdir -p "$R/cfg"
printf 'arm\trc\n' > "$R/stills-status.tsv"
for world in 512:terrarium-512 wide:terrarium-wide; do
  name=${world%%:*}; cfg=$W/config/desktop/${world#*:}.toml
  for mode in simulate direct; do
    v="$R/cfg/$name-$mode.toml"
    { cat "$cfg"; printf '\n\n[world.founding]\nwater_preroll = "%s"\n' "$mode"; } > "$v"
    out="$R/$name-$mode"; mkdir -p "$out"
    FWC_SEED=1 FWC_FOUND_TICKS=0 timeout 5400 "$W/scripts/run-study.py" --slot 0 -- "$bin" "$out" "$v" "$out/save" 1600 900 > "$out/stdout.log" 2> "$out/stderr.log"
    printf '%s-%s\t%s\n' "$name" "$mode" "$?" >> "$R/stills-status.tsv"
  done
done
python3 -I "$W/scripts/founding-fast-b/sheet.py" "$R" > "$R/sheet.log" 2>&1
echo "sheet rc=$?" >> "$R/stills-status.tsv"
printf 'stills finished; read stills-status.tsv and the *-sheet.png files\n' > "$R/DONE"
cp "$R/DONE" "$lab_out/DONE"
