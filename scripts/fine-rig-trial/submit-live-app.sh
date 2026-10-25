#!/usr/bin/env bash
# LIVE-APP: submit the SKIN-vs-LIVE app film and timing job to labd at this tree's HEAD, the
# build in its prebuild so it happens before GPU admission. LIVE-WARM-2 (LAB-TIMING): the
# films and the switch share the 5090 (`argv`); the one-pass timing rows alone have it to
# themselves afterwards (`timing`, capped at timing_max_min). Prints the job id.
#   submit-live-app.sh RIG_DIR MODELS_DIR ROOT [NAME]
# vram_gb 7 as FINE-SKIN-APP: a whole 4K frame allocates about 5.5 GiB; the example refuses
# past 7 GiB allocated (SKIN_VRAM_BUDGET).
set -euo pipefail
rig_dir="$(realpath "$1")"
models_dir="$(realpath "$2")"
root="$(realpath -m "$3")"
name="${4:-live-app}"
tree="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
commit="$(git -C "$tree" rev-parse HEAD)"
[[ -f "$rig_dir/rig.json" ]] || { echo "no $rig_dir/rig.json" >&2; exit 1; }
[[ -f "$models_dir/frondgrazer.fvx" ]] || { echo "no $models_dir/frondgrazer.fvx" >&2; exit 1; }
spec="$(mktemp --suffix=.json)"
python3 - "$spec" "$tree" "$commit" "$rig_dir" "$models_dir" "$root" "$name" <<'PY'
import json, sys
spec, tree, commit, rig, models, root, name = sys.argv[1:]
job = f"{tree}/scripts/fine-rig-trial/live-app-job.sh"
json.dump({
    "kind": "command",
    "name": name,
    "prebuild": ["bash", job, "build"],
    "argv": ["bash", job, "run", "{out}", commit, rig, models, root],
    "timing": ["bash", job, "timing", "{out}", commit, rig, models, root],
    "timing_max_min": 15,
    "gpu_share": True,
    "cwd": tree,
    "hosts": ["desktop"],
    "threads": 4,
    "mem_gb": 24,
    "l3": True,
    "gpu": "5090",
    "vram_gb": 7,
    "est_h": 1.0,
    "timeout_h": 3,
    "done_marker": "DONE",
    "fail_marker": "FAILED",
    "priority": 10,
    # CUBARIUM_RENDER_TIMING: the cache saves, bakes and the capture's slow frames on one
    # clock in capture.log (LIVE-WARM).
    "env": {"MESA_VK_DEVICE_SELECT": "10de:2b85!", "CUBARIUM_RENDER_TIMING": "1"},
}, open(spec, "w"), indent=1)
PY
/home/wrysk/wryskware/cubarium/scripts/lab/lab submit "$spec"
