#!/usr/bin/env bash
# MODELS-WORLD: the art tool that writes the colony's building model candidates (art/buildings/,
# round 2) into the game's tracked folder assets/building-models ([render.buildings] models_dir),
# when they are missing or older than their sources. The game and the launch scripts only read
# that folder (the game loads nothing from art/: AGENTS.md); whoever changes a building design
# runs this and commits assets/building-models with the change.
#
#   scripts/make-building-models.sh           # only when missing or stale (a few seconds)
#   scripts/make-building-models.sh --force   # always
#   OUT=dir scripts/make-building-models.sh   # elsewhere
#
# Needs python3 with numpy. Prints what it did; exits non-zero if the build fails.
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
out=${OUT:-$repo/assets/building-models}
src=("$repo"/art/buildings/build_r2.py "$repo"/art/buildings/designs_r2.py "$repo"/art/buildings/finelib.py)
stamp="$out/info.json"
stale=0
if [[ "${1:-}" == "--force" || ! -f "$stamp" || ! -f "$out/palette.json" ]]; then
    stale=1
else
    for f in "${src[@]}"; do
        [[ "$f" -nt "$stamp" ]] && stale=1
    done
    # Every model info.json names must be there.
    if [[ $stale == 0 ]]; then
        while read -r name; do
            [[ -f "$out/$name.fvx" ]] || { stale=1; break; }
        done < <(python3 -c 'import json,sys; [print(m["name"]) for m in json.load(open(sys.argv[1]))["models"]]' "$stamp")
    fi
fi
if [[ $stale == 0 ]]; then
    echo "building models up to date in $out"
    exit 0
fi
mkdir -p "$out"
echo "making the building models in $out"
python3 "$repo/art/buildings/build_r2.py" "$out" >/dev/null
echo "made $(ls "$out"/*.fvx | wc -l) building models in $out"
