#!/usr/bin/env python3
"""VLM-WATCH: a local vision model rates how watchable a short capture is (rudimentary loop).

    scripts/studies/vlm_watch.py --clip brain=a.mp4 --clip rules=b.mp4 --out DIR
    scripts/studies/vlm_watch.py --clip rules=pair.mp4:left --clip brain=pair.mp4:right --out DIR

Wrysk, 2026-10-15 (score topic 6): brains reach the cube only after watchability readouts and
an MP4 he has seen; aesthetic tuning is a later pass, maybe "a VLM loop with gemma or qwen
locally to look at short timelapses". This is the first cut of that loop.

Each clip (an MP4, or one half of a side-by-side MP4 with `:left` / `:right`) becomes two
images, because the server takes at most 4 images and no video:
- a contact sheet of `--frames` frames in time order, each stamped with its time;
- a motion trail: the clip's median background, every pixel that moved coloured by when
  (blue early, yellow late), and the last frame's animals in true colour on top.
The model gets a rubric (purposeful, smooth, active, natural, readable; flags for dithering,
parking, clumping, glitches) and answers in JSON. Images, prompt and answer land in --out.

Backends: `qwen` (default) is the local vLLM `qwen-chat` service (Qwen3.8-27B, vision, 4
images per prompt, 32k context) at --url, ~3 s an ask. `codex` runs `codex exec` with the
images attached (`--model gpt-6.1-sol --effort medium`, or `gpt-6-luna`), ~12 s an ask, on
Wrysk's Codex quota. First comparison (2026-10-15, the loftstrider-defence clip): Sol 6.1
described the motion most accurately; the models disagreed on which clip to prefer.

The model sees pictures, not the sim: its ratings are a first screen for a person, never a
score a brain trains on.
"""
import argparse
import base64
import io
import json
import re
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

RUBRIC = """You are judging how watchable animal behaviour is in an ambient voxel ecosystem that runs \
on a small decorative display. Viewers glance at it now and then; animals should read as \
living creatures going about their lives. Judge how the motion reads, not the animals' \
strategy: a family bunching together under threat, or a pack circling prey, is natural.
{context}
You get {n} clip(s): {names}. For each clip there are two images, in this order:
1. a contact sheet: {frames} frames in time order (left to right, then top to bottom), each \
stamped with its time in seconds;
2. a motion trail: the still background, every moving pixel's path coloured by time (blue = \
early, yellow = late), and the final positions in true colour on top.

Rate each clip from 1 (bad) to 5 (good) on:
- purposeful: movements look goal-directed (heading somewhere, to food, to kin, away from danger);
- smooth: no jitter, no rapid back-and-forth dithering, no spinning on the spot;
- active: not parked frozen the whole time (resting that looks like rest is fine);
- natural: would read as a real animal's behaviour;
- readable: a viewer could tell what is going on.
Flags (any that apply): "dithering", "parked", "overlap" (bodies passing through each other), \
"glitch", "offscreen", "nothing_happens".
Then say which clip is more watchable, or "tie".

Answer with JSON only, no prose around it:
{{"clips": {{"<name>": {{"purposeful": n, "smooth": n, "active": n, "natural": n, "readable": n, \
"flags": [...], "note": "<= 2 sentences on what the animals do"}}}}, "preferred": "<name or tie>", \
"why": "<= 2 sentences"}}"""


def probe(path):
    out = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
                          "stream=width,height", "-show_entries", "format=duration", "-of", "json", path],
                         check=True, capture_output=True, text=True).stdout
    j = json.loads(out)
    s = j["streams"][0]
    return int(s["width"]), int(s["height"]), float(j["format"]["duration"])


def read_frames(path, half, count):
    """`count` evenly spaced frames (and their times) as RGB arrays, cropped to `half`."""
    w, h, dur = probe(path)
    crop = {"left": f"crop={w // 2}:{h}:0:0,", "right": f"crop={w // 2}:{h}:{w // 2}:0,"}.get(half, "")
    cw = w // 2 if half else w
    fps = count / dur
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-vf", f"{crop}fps={fps:.6f}",
                          "-frames:v", str(count), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
                         check=True, capture_output=True).stdout
    frames = np.frombuffer(raw, np.uint8).reshape(-1, h, cw, 3)
    times = [(i + 0.5) / fps for i in range(len(frames))]
    return frames, times


def fit(img, longest):
    scale = longest / max(img.size)
    return img.resize((round(img.width * scale), round(img.height * scale)), Image.LANCZOS) if scale < 1 else img


def sheet(frames, times, longest):
    n = len(frames)
    cols = int(np.ceil(np.sqrt(n)))
    rows = int(np.ceil(n / cols))
    h, w = frames.shape[1:3]
    cell_w = longest // cols
    cell_h = round(h * cell_w / w)
    out = Image.new("RGB", (cell_w * cols, cell_h * rows), (0, 0, 0))
    draw = ImageDraw.Draw(out)
    for i, (f, t) in enumerate(zip(frames, times)):
        x, y = (i % cols) * cell_w, (i // cols) * cell_h
        out.paste(Image.fromarray(f).resize((cell_w, cell_h), Image.LANCZOS), (x, y))
        draw.rectangle([x, y, x + 58, y + 16], fill=(0, 0, 0))
        draw.text((x + 3, y + 3), f"t={t:.0f}s", fill=(255, 255, 255))
        draw.rectangle([x, y, x + cell_w - 1, y + cell_h - 1], outline=(0, 0, 0), width=2)
    return out


def trail(frames, longest, threshold):
    bg = np.median(frames, axis=0).astype(np.float32)
    out = bg * 0.55
    n = len(frames)
    for i, f in enumerate(frames):
        moved = np.abs(f.astype(np.float32) - bg).max(axis=2) > threshold
        t = i / max(n - 1, 1)
        colour = np.array([60 + 195 * t, 90 + 150 * t, 255 * (1 - t) + 40 * t], np.float32)
        out[moved] = colour
    last = frames[-1].astype(np.float32)
    now = np.abs(last - bg).max(axis=2) > threshold
    out[now] = last[now]
    return fit(Image.fromarray(out.clip(0, 255).astype(np.uint8)), longest)


def data_url(img):
    buf = io.BytesIO()
    img.save(buf, "PNG")
    return "data:image/png;base64," + base64.b64encode(buf.getvalue()).decode()


def ask(url, model, images, text, think, max_tokens):
    content = [{"type": "image_url", "image_url": {"url": data_url(i)}} for i in images]
    content.append({"type": "text", "text": text})
    body = {"model": model, "max_tokens": max_tokens, "temperature": 0.2,
            "chat_template_kwargs": {"enable_thinking": think},
            "messages": [{"role": "user", "content": content}]}
    req = urllib.request.Request(url.rstrip("/") + "/v1/chat/completions", json.dumps(body).encode(),
                                 {"Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(req, timeout=600))


def ask_codex(model, effort, paths, labels, text):
    """One `codex exec` with the images attached, run from an empty directory so it loads no
    repo instructions; returns the final message."""
    lead = ("The attached images are, in order: " + ", ".join(labels) +
            ". Answer only from the images; don't run commands or read files.\n\n")
    with tempfile.TemporaryDirectory() as cwd:
        last = Path(cwd) / "last.txt"
        cmd = ["codex", "exec", "--skip-git-repo-check", "--ephemeral", "-s", "read-only", "-C", cwd,
               "-m", model, "-c", f"model_reasoning_effort={effort}", "-o", str(last)]
        for p in paths:
            cmd += ["-i", str(p)]
        subprocess.run(cmd + ["-"], input=lead + text, text=True, check=True, capture_output=True, timeout=600)
        return last.read_text()


def parse_json(text):
    m = re.search(r"\{.*\}", text or "", re.S)
    if not m:
        return None
    try:
        return json.loads(m.group(0))
    except json.JSONDecodeError:
        return None


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--clip", action="append", required=True,
                    help="NAME=PATH[:left|:right]; at most 2 clips (the server takes 4 images)")
    ap.add_argument("--out", required=True, help="directory for the images, prompt and answer")
    ap.add_argument("--frames", type=int, default=9, help="frames on each contact sheet")
    ap.add_argument("--trail-frames", type=int, default=90, help="frames blended into each motion trail")
    ap.add_argument("--threshold", type=float, default=40.0,
                    help="per-channel change (0-255) from the median background that counts as moved")
    ap.add_argument("--longest", type=int, default=1000,
                    help="longest image edge in pixels (the server caps an image near 1M pixels)")
    ap.add_argument("--backend", choices=("qwen", "codex"), default="qwen")
    ap.add_argument("--url", default="http://127.0.0.1:8001", help="qwen backend: the vLLM server")
    ap.add_argument("--model", default=None, help="default qwen3.8-27b (qwen) or gpt-6.1-sol (codex)")
    ap.add_argument("--effort", default="medium", help="codex backend: reasoning effort")
    ap.add_argument("--think", action="store_true", help="let the model reason first (slower)")
    ap.add_argument("--context", default="", help="what the clips show, e.g. 'a loftstrider family "
                    "(adult and calf) as three Veilhounds approach'")
    ap.add_argument("--repeats", type=int, default=3,
                    help="ask this many times; ratings are averaged and preferences counted (answers vary)")
    ap.add_argument("--max-tokens", type=int, default=1200)
    a = ap.parse_args()
    if len(a.clip) > 2:
        sys.exit("at most 2 clips: each takes 2 of the server's 4 image slots")
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    model = a.model or ("gpt-6.1-sol" if a.backend == "codex" else "qwen3.8-27b")
    names, images, paths, labels = [], [], [], []
    for spec in a.clip:
        name, _, rest = spec.partition("=")
        path, _, half = rest.rpartition(":") if rest.endswith((":left", ":right")) else (rest, "", "")
        names.append(name)
        frames, times = read_frames(path, half, a.frames)
        s = sheet(frames, times, a.longest)
        many, _ = read_frames(path, half, a.trail_frames)
        t = trail(many, a.longest, a.threshold)
        s.save(out / f"{name}-sheet.png")
        t.save(out / f"{name}-trail.png")
        images += [s, t]
        paths += [out / f"{name}-sheet.png", out / f"{name}-trail.png"]
        labels += [f"{name}'s contact sheet", f"{name}'s motion trail"]
    context = f"What the clips show: {a.context}\n" if a.context else ""
    text = RUBRIC.format(n=len(names), names=", ".join(names), frames=a.frames, context=context)
    (out / "prompt.txt").write_text(text)
    t0 = time.time()
    answers = []
    for _ in range(a.repeats):
        if a.backend == "codex":
            raw = ask_codex(model, a.effort, paths, labels, text)
            answers.append({"answer": parse_json(raw), "raw": raw})
            continue
        r = ask(a.url, model, images, text, a.think, a.max_tokens)
        msg = r["choices"][0]["message"]
        answers.append({"answer": parse_json(msg.get("content")), "usage": r.get("usage"), "raw": msg.get("content"),
                        "reasoning": msg.get("reasoning_content") or msg.get("reasoning")})
    summary = summarise(names, [x["answer"] for x in answers])
    record = {"clips": a.clip, "backend": a.backend, "model": model, "context": a.context,
              "seconds": round(time.time() - t0, 1),
              "summary": summary, "answers": answers}
    (out / "answer.json").write_text(json.dumps(record, indent=1))
    print(json.dumps({"seconds": record["seconds"], **summary}, indent=1))


def summarise(names, answers):
    """Mean ratings per clip, flag counts, preference votes and notes over the parsed answers."""
    ok = [x for x in answers if x and isinstance(x.get("clips"), dict)]
    keys = ("purposeful", "smooth", "active", "natural", "readable")
    clips = {}
    for name in names:
        rated = [x["clips"].get(name) for x in ok if isinstance(x["clips"].get(name), dict)]
        means = {k: round(float(np.mean([r[k] for r in rated if isinstance(r.get(k), (int, float))])), 2)
                 for k in keys if any(isinstance(r.get(k), (int, float)) for r in rated)}
        flags = {}
        for r in rated:
            for f in r.get("flags") or []:
                flags[f] = flags.get(f, 0) + 1
        clips[name] = {"mean": means, "flags": flags, "notes": [r.get("note") for r in rated]}
    votes = {}
    for x in ok:
        votes[str(x.get("preferred"))] = votes.get(str(x.get("preferred")), 0) + 1
    return {"parsed": f"{len(ok)}/{len(answers)}", "clips": clips, "preferred": votes,
            "why": [x.get("why") for x in ok]}


if __name__ == "__main__":
    main()
