#!/usr/bin/env python3
"""Enqueue a saved API-format workflow on the local ComfyUI and fetch the result.

Loopback only (127.0.0.1:8188 by default). Standard library only.

    comfy_run.py WORKFLOW.json --out DIR/0003.png \
        --set 4.inputs.prompt=@prompt.txt --set 6.inputs.seed=12345

`--set NODE.inputs.KEY=VALUE` overrides one widget; `=@path` reads the value from a
file; numbers and booleans are coerced when the JSON already holds that type.
Prints one line: `<out> | <WxH> | seed=<n> | <seconds>s`.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import shutil
import sys
import time
import urllib.parse
import urllib.request

DEFAULT_HOST = "http://127.0.0.1:8188"


def _post(host: str, route: str, payload: dict) -> dict:
    data = json.dumps(payload).encode()
    req = urllib.request.Request(
        host + route, data=data, headers={"Content-Type": "application/json"}
    )
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            return json.loads(r.read())
    except urllib.error.HTTPError as e:  # ComfyUI puts the real reason in the body
        print(e.read().decode()[:4000], file=sys.stderr)
        raise


def _get(host: str, route: str) -> dict:
    with urllib.request.urlopen(host + route, timeout=60) as r:
        return json.loads(r.read())


def apply_set(wf: dict, spec: str) -> None:
    path, _, value = spec.partition("=")
    if value.startswith("@"):
        value = pathlib.Path(value[1:]).read_text()
    node = wf
    keys = path.split(".")
    for k in keys[:-1]:
        node = node[k]
    last = keys[-1]
    old = node.get(last)
    if isinstance(old, bool):
        node[last] = value.lower() in ("1", "true", "yes")
    elif isinstance(old, int) and not isinstance(old, bool):
        node[last] = int(value)
    elif isinstance(old, float):
        node[last] = float(value)
    else:
        node[last] = value


def _upload(host: str, path: pathlib.Path) -> str:
    boundary = "----cubariumref"
    body = (
        f"--{boundary}\r\nContent-Disposition: form-data; name=\"overwrite\"\r\n\r\ntrue\r\n"
        f"--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; "
        f"filename=\"{path.name}\"\r\nContent-Type: image/png\r\n\r\n"
    ).encode() + path.read_bytes() + f"\r\n--{boundary}--\r\n".encode()
    req = urllib.request.Request(host + "/upload/image", data=body,
                                 headers={"Content-Type": f"multipart/form-data; boundary={boundary}"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.loads(r.read())["name"]


REF_NODES = ("TextEncodeQwenImage21", "ReferenceMultiLatent")


def wire_refs(wf: dict, refs: list[str], host: str) -> None:
    """Refs go on the reference node's autogrow input through LoadImage nodes 480, 481, ...

    Qwen 2.1 (`TextEncodeQwenImage21`) names them images.image_1, image_2, ...; FLUX 3 Klein's
    `ReferenceMultiLatent` names them images.image0, image1, ... (the prompt's <ref_image_0>, ...).
    """
    enc = next(n for n in wf.values() if n.get("class_type") in REF_NODES)
    first = 1 if enc["class_type"] == "TextEncodeQwenImage21" else 0
    sep = "_" if first == 1 else ""
    for k in [k for k in enc["inputs"] if k.startswith("images.")]:
        del enc["inputs"][k]
    for k in [k for k, n in wf.items() if n.get("class_type") == "LoadImage"]:
        del wf[k]
    for i, r in enumerate(refs):
        nid = str(480 + i)
        wf[nid] = {"class_type": "LoadImage", "inputs": {"image": _upload(host, pathlib.Path(r))}}
        enc["inputs"][f"images.image{sep}{i + first}"] = [nid, 0]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("workflow")
    ap.add_argument("--out", required=True, help="where to write the first output image")
    ap.add_argument("--set", action="append", default=[], dest="sets")
    ap.add_argument("--host", default=DEFAULT_HOST)
    ap.add_argument("--ref", action="append", default=[],
                    help="reference image (repeatable): uploaded and wired, in order, to the "
                         "TextEncodeQwenImage21 (images.image_1..) or ReferenceMultiLatent "
                         "(images.image0..) node via LoadImage nodes 480, 481, ...; "
                         "unused LoadImage slots in the workflow are removed")
    ap.add_argument("--batch", type=int, default=0,
                    help="set batch_size on every EmptyLatentImage node; all images share the seed "
                         "and are saved as <stem>-b<i>.png (batch_index i)")
    ap.add_argument("--timeout", type=float, default=900.0)
    a = ap.parse_args()

    wf = json.loads(pathlib.Path(a.workflow).read_text())
    for s in a.sets:
        apply_set(wf, s)
    if a.ref or any(n.get("class_type") == "LoadImage" for n in wf.values()):
        if any(n.get("class_type") in REF_NODES for n in wf.values()):
            wire_refs(wf, a.ref, a.host)
        else:  # edit workflows: upload whatever file each LoadImage names (a path on disk)
            for n in wf.values():
                if n.get("class_type") == "LoadImage" and pathlib.Path(n["inputs"]["image"]).is_file():
                    n["inputs"]["image"] = _upload(a.host, pathlib.Path(n["inputs"]["image"]))

    if a.batch:
        for n in wf.values():
            if n.get("class_type") in ("EmptyLatentImage", "EmptySD3LatentImage", "EmptyFlux2LatentImage"):
                n["inputs"]["batch_size"] = a.batch
            elif n.get("class_type") == "RepeatLatentBatch":
                n["inputs"]["amount"] = a.batch
    t0 = time.time()
    resp = _post(a.host, "/prompt", {"prompt": wf})
    pid = resp["prompt_id"]
    hist: dict = {}
    while time.time() - t0 < a.timeout:
        time.sleep(2.0)
        hist = _get(a.host, f"/history/{pid}").get(pid, {})
        if hist.get("status", {}).get("completed"):
            break
        if hist.get("status", {}).get("status_str") == "error":
            print(json.dumps(hist.get("status"), indent=2)[:2000], file=sys.stderr)
            return 2
    else:
        print(f"timeout after {a.timeout}s", file=sys.stderr)
        return 3

    images = [
        im
        for node in hist.get("outputs", {}).values()
        for im in node.get("images", [])
        if im.get("type") == "output"
    ]
    if not images:
        print("no output images", file=sys.stderr)
        return 4
    out = pathlib.Path(a.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    outs = [out] if len(images) == 1 else [out.with_name(f"{out.stem}-b{i}{out.suffix}") for i in range(len(images))]
    sizes = []
    for im, dst in zip(images, outs):
        q = urllib.parse.urlencode(
            {"filename": im["filename"], "subfolder": im.get("subfolder", ""), "type": "output"}
        )
        with urllib.request.urlopen(f"{a.host}/view?{q}", timeout=120) as r, dst.open("wb") as f:
            shutil.copyfileobj(r, f)
        try:
            from PIL import Image

            sizes.append("x".join(str(v) for v in Image.open(dst).size))
        except Exception:
            sizes.append("?")
    seed = next(
        (
            n["inputs"]["seed"]
            for n in wf.values()
            if isinstance(n.get("inputs"), dict) and "seed" in n["inputs"]
        ),
        "?",
    )
    for i, (dst, size) in enumerate(zip(outs, sizes)):
        print(f"{dst} | {size} | seed={seed} | batch_index={i} | {time.time() - t0:.1f}s")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
