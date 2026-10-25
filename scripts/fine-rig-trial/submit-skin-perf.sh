#!/usr/bin/env bash
# FINE-SKIN-PERF: submit the whole-frame cost job to labd (5090 lane, shared) at this tree's
# HEAD. Prints the job id.
#   submit-skin-perf.sh RIG_DIR
# vram_gb 7: a whole 4K frame of today's renderer allocates about 5.5 GiB (about 650 B a pixel;
# FREE-CAM-OOM measured 5.42 GiB at 4K), and nvidia-smi has shown the process up to 1 GiB over
# the allocator's count; the example refuses past 7 GiB allocated (SKIN_VRAM_BUDGET).
set -euo pipefail
rig_dir="$(realpath "$1")"
tree="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
commit="$(git -C "$tree" rev-parse HEAD)"
[[ -f "$rig_dir/rig.json" ]] || { echo "no $rig_dir/rig.json" >&2; exit 1; }
spec="$(mktemp --suffix=.json)"
python3 - "$spec" "$tree" "$commit" "$rig_dir" <<'PY'
import json, sys
spec, tree, commit, rig = sys.argv[1:]
json.dump({
    "kind": "command",
    "name": "fine-skin-perf",
    "argv": ["bash", f"{tree}/scripts/fine-rig-trial/skin-perf-job.sh", "{out}", commit, rig],
    "cwd": tree,
    "hosts": ["desktop"],
    "threads": 4,
    "mem_gb": 24,
    "l3": True,
    "gpu": "5090",
    "gpu_share": True,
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
