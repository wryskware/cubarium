#!/usr/bin/env python3
"""Image to coloured 3D mesh with TRELLIS.2 (Microsoft, MIT) through ComfyUI's native nodes.

Uploads a figure image and its mask (white = figure), queues
art/gen/workflows/trellis2-i2m.json, waits (bounded) and copies the GLB to --out. The GLB
carries vertex colours (COLOR_0, linear: PaintMesh stores pow(sRGB, 2.2)) painted from
TRELLIS.2's own texture voxels; voxel_from_mesh.py --colour-from mesh reads them.

Use the same prepared input as Hunyuan3D: img2mesh_hunyuan.py prep writes X.png and
X-placed-mask.png (the mask in X's own frame; X-mask.png is the source crop's mask and does
not line up). The workflow crops to the mask itself (ImageCropToMask, pad 1.0, black behind).

    img2mesh_trellis2.py --image DIR/input.png [--mask DIR/input-mask.png] --out DIR/mesh.glb
        [--seed S]   (S replaces all four sampler seeds; default = the template's 56/42/42/43)
"""

from __future__ import annotations

import argparse
import json
import pathlib
import shutil
import subprocess
import sys
import time
import urllib.error
import urllib.request

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from img2mesh_hunyuan import COMFY_OUT, HOST, WF, _upload  # noqa: E402


def vram_used_mib() -> int | None:
    try:
        r = subprocess.run(["nvidia-smi", "--query-gpu=memory.used", "--format=csv,noheader,nounits", "-i", "0"],
                           capture_output=True, text=True, timeout=10)
        return int(r.stdout.strip())
    except Exception:
        return None


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--image", required=True)
    ap.add_argument("--mask", help="white = figure, same size as the image; default <image stem>-placed-mask.png")
    ap.add_argument("--out", required=True)
    ap.add_argument("--seed", type=int)
    ap.add_argument("--timeout", type=float, default=260.0)
    a = ap.parse_args()
    img = pathlib.Path(a.image)
    mask = pathlib.Path(a.mask) if a.mask else img.with_name(img.stem + "-placed-mask.png")
    from PIL import Image
    if Image.open(img).size != Image.open(mask).size:
        raise SystemExit(f"mask {mask} is not the image's size (ImageCropToMask would stretch it)")
    wf = json.loads((WF / "trellis2-i2m.json").read_text())
    wf["5"]["inputs"]["image"] = _upload(img)
    wf["6"]["inputs"]["image"] = _upload(mask)
    if a.seed is not None:
        for n in wf.values():
            if n["class_type"] == "KSampler":
                n["inputs"]["seed"] = a.seed
    wf["26"]["inputs"]["filename_prefix"] = f"mesh/cubarium-trellis2/{pathlib.Path(a.out).stem}"
    t0 = time.time()
    req = urllib.request.Request(HOST + "/prompt", data=json.dumps({"prompt": wf}).encode(),
                                 headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            pid = json.loads(r.read())["prompt_id"]
    except urllib.error.HTTPError as e:
        print(e.read().decode()[:4000], file=sys.stderr)
        raise
    peak = 0
    while True:
        with urllib.request.urlopen(f"{HOST}/history/{pid}", timeout=60) as r:
            hist = json.loads(r.read()).get(pid)
        if hist and hist.get("status", {}).get("completed"):
            break
        if hist and hist.get("status", {}).get("status_str") == "error":
            print(json.dumps(hist["status"], indent=1)[:4000], file=sys.stderr)
            return 1
        if time.time() - t0 > a.timeout:
            print(f"timeout; prompt {pid} still queued/running", file=sys.stderr)
            return 2
        peak = max(peak, vram_used_mib() or 0)
        time.sleep(1)
    files = [f for node in hist["outputs"].values() for key in ("3d", "result", "meshes")
             for f in node.get(key, []) if isinstance(f, dict) and "filename" in f]
    if not files:
        print(json.dumps(hist["outputs"])[:2000], file=sys.stderr)
        return 1
    f = files[0]
    src = COMFY_OUT / f.get("subfolder", "") / f["filename"]
    out = pathlib.Path(a.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, out)
    print(f"{out} | seeds={a.seed if a.seed is not None else 'template'} | {time.time() - t0:.1f}s (queue + run) "
          f"| GPU 0 peak used {peak} MiB (whole card, sampled 1/s)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
