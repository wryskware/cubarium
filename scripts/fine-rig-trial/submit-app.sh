#!/usr/bin/env bash
# FINE-SKIN-APP: submit the app-path film and timing job to labd (the 5090 to itself, no
# sharing: the timings must be uncontended) at this tree's HEAD. Prints the job id.
#   submit-app.sh RIG_DIR MODELS_DIR ROOT [NAME]
# vram_gb 7 as FINE-SKIN-PERF: a whole 4K frame allocates about 5.5 GiB; the example refuses
# past 7 GiB allocated (SKIN_VRAM_BUDGET).
set -euo pipefail
rig_dir="$(realpath "$1")"
models_dir="$(realpath "$2")"
root="$(realpath -m "$3")"
name="${4:-fine-skin-app}"
tree="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
commit="$(git -C "$tree" rev-parse HEAD)"
[[ -f "$rig_dir/rig.json" ]] || { echo "no $rig_dir/rig.json" >&2; exit 1; }
[[ -f "$models_dir/frondgrazer.fvx" ]] || { echo "no $models_dir/frondgrazer.fvx" >&2; exit 1; }
spec="$(mktemp --suffix=.json)"
python3 - "$spec" "$tree" "$commit" "$rig_dir" "$models_dir" "$root" "$name" <<'PY'
import json, sys
spec, tree, commit, rig, models, root, name = sys.argv[1:]
json.dump({
    "kind": "command",
    "name": name,
    "argv": ["bash", f"{tree}/scripts/fine-rig-trial/app-job.sh", "{out}", commit, rig, models, root],
    "cwd": tree,
    "hosts": ["desktop"],
    "threads": 4,
    "mem_gb": 24,
    "l3": True,
    "gpu": "5090",
    "vram_gb": 7,
    "est_h": 0.75,
    "timeout_h": 3,
    "done_marker": "DONE",
    "fail_marker": "FAILED",
    "priority": 10,
    "env": {"MESA_VK_DEVICE_SELECT": "10de:2b85!"},
}, open(spec, "w"), indent=1)
PY
/home/wrysk/wryskware/cubarium/scripts/lab/lab submit "$spec"
