#!/usr/bin/env bash
# FINE-RIG trial, Arm SKIN: submit the capture job to labd (5090 lane, shared, 4 GiB) at this
# tree's HEAD. Prints the job id.
#   submit-skin.sh RIG_DIR [smoke|full]   (full by default)
# `full` needs rig.json's walk clip to carry "speed_mps" (the herd walks at it).
set -euo pipefail
rig_dir="$(realpath "$1")"
mode="${2:-full}"
tree="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
commit="$(git -C "$tree" rev-parse HEAD)"
[[ -f "$rig_dir/rig.json" ]] || { echo "no $rig_dir/rig.json" >&2; exit 1; }
if [[ "$mode" == full ]]; then
  python3 -c 'import json,sys; c=[c for c in json.load(open(sys.argv[1]))["clips"] if c["name"]=="walk"]; sys.exit(0 if c and "speed_mps" in c[0] else 1)' "$rig_dir/rig.json" \
    || { echo "rig.json's walk clip has no speed_mps yet; not submitting the full capture" >&2; exit 1; }
fi
spec="$(mktemp --suffix=.json)"
python3 - "$spec" "$tree" "$commit" "$mode" "$rig_dir" <<'PY'
import json, sys
spec, tree, commit, mode, rig = sys.argv[1:]
json.dump({
    "kind": "command",
    "name": f"fine-rig-skin-{mode}",
    "argv": ["bash", f"{tree}/scripts/fine-rig-trial/skin-job.sh", "{out}", commit, mode, rig],
    "cwd": tree,
    "hosts": ["desktop"],
    "threads": 4,
    "mem_gb": 24,
    "l3": True,
    "gpu": "5090",
    "gpu_share": True,
    "vram_gb": 4,
    "est_h": 0.5 if mode == "smoke" else 1.5,
    "timeout_h": 2 if mode == "smoke" else 4,
    "done_marker": "DONE",
    "fail_marker": "FAILED",
    "priority": 10,
    "env": {"MESA_VK_DEVICE_SELECT": "10de:2b85!"},
}, open(spec, "w"), indent=1)
PY
/home/wrysk/wryskware/cubarium/scripts/lab/lab submit "$spec"
