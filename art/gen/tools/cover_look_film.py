#!/usr/bin/env python3
"""LOOK-GRASS: put cover_look_capture's per-arm films side by side in a grid, each with a big
label in a band above it (never over the picture), real time, x264 yuv444p crf 12.

  cover_look_film.py FILMS_DIR OUT.mp4 --arms today,control,G-A,... [--cols 4] [--title TEXT]
"""
import argparse
import os
import subprocess
import sys

FONT = "/usr/share/fonts/noto/NotoSans-Bold.ttf"
LABELS = {
    "today": "today (the app)",
    "control": "control (today's cells, fine path)",
    "G-A": "G-A blade tufts",
    "G-B": "G-B mosaic cells",
    "G-C": "G-C swaths and tussocks",
    "G-D-still": "G-D still air (= G-A)",
    "G-D": "G-D wind-combed, wind on",
    "G-E": "G-E low turf + seed heads",
}


def esc(t):
    return t.replace("\\", "\\\\").replace(":", "\\:").replace("'", "").replace(",", "\\,")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("films")
    p.add_argument("out")
    p.add_argument("--arms", required=True)
    p.add_argument("--cols", type=int, default=4)
    p.add_argument("--title", default="")
    a = p.parse_args()
    arms = a.arms.split(",")
    band = 80
    cmd = ["ffmpeg", "-nostdin", "-y", "-v", "error"]
    for arm in arms:
        path = os.path.join(a.films, arm + ".mp4")
        if not os.path.exists(path):
            sys.exit(f"missing {path}")
        cmd += ["-i", path]
    parts = []
    for i, arm in enumerate(arms):
        label = esc(LABELS.get(arm, arm))
        parts.append(f"[{i}:v]pad=iw:ih+{band}:0:{band}:color=0x18191c,"
                     f"drawtext=fontfile={FONT}:text='{label}':x=20:y=16:fontsize=44:fontcolor=white[v{i}]")
    n = len(arms)
    cols = min(a.cols, n)
    rows = (n + cols - 1) // cols
    # Fill an incomplete last row with black so the grid is whole.
    for k in range(n, rows * cols):
        parts.append(f"[v0]drawbox=c=0x18191c:t=fill[v{k}]")
    inputs = "".join(f"[v{k}]" for k in range(rows * cols))
    # xstack layout: column offset as sums of w0, row offset as sums of h0.
    layout = "|".join(
        ("+".join(["w0"] * (k % cols)) or "0") + "_" + ("+".join(["h0"] * (k // cols)) or "0")
        for k in range(rows * cols))
    tail = f"{inputs}xstack=inputs={rows * cols}:layout={layout}"
    if a.title:
        tail += f",pad=iw:ih+70:0:70:color=0x18191c,drawtext=fontfile={FONT}:text='{esc(a.title)}':x=20:y=14:fontsize=40:fontcolor=0xaab0c0"
    tail += "[out]"
    graph = ";".join(parts + [tail])
    # [v0] is used twice when padding: split it first.
    if rows * cols > n:
        graph = graph.replace(f"[v0];", "[v0pre];", 1)
        graph = graph.replace("[v0pre];", "[v0pre];[v0pre]split=2[v0][vfill];", 1)
        graph = graph.replace("[v0]drawbox", "[vfill]drawbox")
    cmd += ["-filter_complex", graph, "-map", "[out]", "-r", "60", "-c:v", "libx264", "-preset", "medium",
            "-pix_fmt", "yuv444p", "-crf", "12", "-threads", "4", a.out]
    subprocess.run(cmd, check=True)
    print(a.out)


if __name__ == "__main__":
    main()
