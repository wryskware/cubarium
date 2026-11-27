"""Write the capture's shot list for round 2 (`build_models_r2_capture`'s SHOTS).

    python3 art/buildings/shots_r2.py MODELS_DIR SHOTS_JSON [panels] [close] [lod] [camps] [film]

With no group named, every group is written. Positions are world voxels (0.125 m); a model's
anchor is the low corner of the air cell over its origin face.

- panels: each candidate on flat ground at a three-quarter view, the finest level, beside a
  colonist-sized figure and the 1 m bar.
- close: each building candidate alone, closer, the finest level.
- lod: one model per subject at every level of its chain: once at the true pixel size where the
  pick draws that level (the app's `normal` detail: a drawn voxel covers 4 px at 1080 rows), once
  with the level forced at one size.
- camps: three camp scenes, one per make, among plants, levels picked as the app would at
  1440 rows.
- film: the wood camp zooming in and out, levels picked on the frame clock (cross-fades).
"""

import json
import math
import os
import sys

C = 16
# The app's `normal` detail (`[render.fine] detail = "normal"`): 4 px a drawn voxel at 1080 rows.
NORMAL_PX_1080 = 4.0
YAW, PITCH = 30.0, 32.0


def cells(i):
    return [v / C for v in i["lo"]], [v / C for v in i["hi"]]


def lineup(infos, cx=80.0, cz=80.0, gap=3.0, figure=True, bar=True):
    """Models left to right, the bar at the left and the figure at the right; returns the
    instances and every instance's box (lo, hi) in world voxels."""
    widths = [cells(i)[1][0] - cells(i)[0][0] for i in infos]
    total = sum(widths) + gap * (len(infos) - 1)
    x = cx - total / 2
    first = x
    inst, boxes = [], []
    zlo = min(cells(i)[0][2] for i in infos)
    for i, w in zip(infos, widths):
        lo, hi = cells(i)
        ax = round(x - lo[0], 3)
        inst.append({"model": i["name"], "pos": [ax, 0, cz]})
        boxes.append(([ax + lo[0], 0, cz + lo[2]], [ax + hi[0], hi[1], cz + hi[2]]))
        x += w + gap
    right = x - gap
    if bar:
        inst.append({"model": "ruler", "pos": [first - 3.0, 0, cz + zlo]})
        boxes.append(([first - 3.0, 0, cz + zlo], [first - 2.0, 8, cz + zlo + 1]))
    if figure:
        inst.append({"model": "figure", "pos": [right + 3.0, 0, cz + zlo + 1.0], "heading": 180})
        boxes.append(([right + 1.8, 0, cz + zlo - 0.2], [right + 4.2, 8.2, cz + zlo + 2.2]))
    return inst, boxes


FOV = 30.0


def framed(name, inst, boxes, size, level=0, margin=1.07, yaw=YAW, pitch=PITCH):
    """A camera that holds every box: the capture's perspective camera (`CoreCamera::framing`:
    `across` voxels span the picture's width at the focus) is emulated on the boxes' corners,
    and the focus and `across` are moved until the corners fill the picture less a margin."""
    cy, sy = math.cos(math.radians(yaw)), math.sin(math.radians(yaw))
    cp, sp = math.cos(math.radians(pitch)), math.sin(math.radians(pitch))
    d = (sy * cp, -sp, cy * cp)
    r = (cy, 0.0, -sy)
    up = (d[1] * r[2] - d[2] * r[1], d[2] * r[0] - d[0] * r[2], d[0] * r[1] - d[1] * r[0])
    th = math.tan(math.radians(FOV) / 2)
    aspect = size[0] / size[1]
    pts = [(x, y, z) for lo, hi in boxes for x in (lo[0], hi[0]) for y in (lo[1], hi[1]) for z in (lo[2], hi[2])]
    focus = [sum(p[a] for p in pts) / len(pts) for a in range(3)]
    across = 16.0
    for _ in range(12):
        dist = across * 0.5 / (th * aspect)
        cam = [focus[a] - d[a] * dist for a in range(3)]
        xs, ys = [], []
        for p in pts:
            q = [p[a] - cam[a] for a in range(3)]
            depth = max(1e-3, sum(q[a] * d[a] for a in range(3)))
            xs.append(sum(q[a] * r[a] for a in range(3)) / (depth * th * aspect))
            ys.append(sum(q[a] * up[a] for a in range(3)) / (depth * th))
        mx, my = (min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2
        for a in range(3):
            focus[a] += r[a] * mx * th * aspect * dist + up[a] * my * th * dist
        across *= max((max(xs) - min(xs)) / 2, (max(ys) - min(ys)) / 2) * margin
    return {"name": name, "size": list(size), "focus": [round(f, 3) for f in focus], "yaw": yaw, "pitch": pitch, "fov": FOV,
            "across": round(across, 3), "level": level, "instances": inst}


PLANTS = [
    ["Vaulttree", 0.8, 24, 74], ["Bloomcrown", 1.0, 39, 63], ["Bloomcrown", 0.7, 72, 62], ["Umbrellafrond", 1.0, 31, 52],
    ["Umbrellafrond", 0.6, 88, 56], ["Lanternberry", 1.0, 52, 62], ["Glowcap", 1.0, 44, 60], ["Velvetpad", 1.0, 78, 56],
    ["Stonecushion", 1.0, 29, 40], ["Springturf", 1.0, 34, 46], ["Springturf", 1.0, 36, 48], ["Springturf", 1.0, 64, 56],
    ["Springturf", 1.0, 66, 54], ["Springturf", 1.0, 98, 45], ["Siphonreed", 1.0, 92, 48], ["Bloomcrown", 0.4, 27, 31],
    ["Umbrellafrond", 0.8, 96, 27],
]


def camp(layout, info, make, k):
    """One make's four buildings with beacon and markers `abc`[k]: the instances and their boxes."""
    row = {b["key"]: b["rows"][0][make] for b in layout["buildings"]}
    marks = layout["marks"][k]
    inst = [
        {"model": row["store"], "pos": [40, 0, 35]},
        {"model": row["bench"], "pos": [60, 0, 27]},
        {"model": row["rack"], "pos": [70, 0, 40]},
        {"model": row["latrine"], "pos": [86, 0, 18]},
        {"model": layout["beacons"][k], "pos": [45, 0, 53]},
        {"model": marks[0], "pos": [60, 0, 49]},
        # "fell this": the ring lies round the umbrellafrond's trunk, a stake or a token stands by it
        {"model": marks[1], "pos": [31, 0, 52] if k == 1 else [34, 0, 49]},
        {"model": marks[2], "pos": [50, 0, 58]},
        {"model": "ruler", "pos": [37, 0, 33]},
        # three colonists: one at the bench's end, one on the rack's stand face, one walking out
        {"model": "figure", "pos": [57.6, 0, 28.6], "heading": 90},
        {"model": "figure", "pos": [70.5, 0, 40.5], "heading": 160},
        {"model": "figure", "pos": [67.5, 0, 50.5], "heading": 125},
    ]
    boxes = []
    for i in inst:
        p = i["pos"]
        if i["model"] in info:
            lo, hi = cells(info[i["model"]])
            boxes.append(([p[0] + lo[0], 0, p[2] + lo[2]], [p[0] + hi[0], hi[1], p[2] + hi[2]]))
        else:
            boxes.append(([p[0] - 1, 0, p[2] - 1], [p[0] + 1, 8, p[2] + 1]))
    return inst, boxes


def main():
    models, out = sys.argv[1], sys.argv[2]
    groups = set(sys.argv[3:]) or {"panels", "close", "lod", "camps", "film"}
    data = json.load(open(os.path.join(models, "info.json")))
    info = {i["name"]: i for i in data["models"]}
    layout = data["layout"]
    flat, camps = [], []
    building_names = [n for b in layout["buildings"] for row in b["rows"] for n in row.values()]

    if "panels" in groups:
        for n in building_names + layout["beacons"]:
            inst, boxes = lineup([info[n]])
            flat.append(framed(f"panels/{n}.png", inst, boxes, (960, 720)))
        for k, names in enumerate(layout["marks"]):
            inst, boxes = lineup([info[n] for n in names], gap=3.0)
            flat.append(framed(f"panels/marks-{'abc'[k]}.png", inst, boxes, (1280, 720)))
    if "close" in groups:
        for n in building_names + layout["beacons"]:
            inst, boxes = lineup([info[n]], figure=False, bar=False)
            flat.append(framed(f"close/{n}.png", inst, boxes, (1440, 1080), margin=1.05))
            # the back, from the other side
            s = framed(f"close/{n}-back.png", inst, boxes, (1440, 1080), margin=1.05, yaw=YAW + 180)
            flat.append(s)
        for k, names in enumerate(layout["marks"]):
            inst, boxes = lineup([info[n] for n in names], gap=2.0, figure=False, bar=False)
            flat.append(framed(f"close/marks-{'abc'[k]}.png", inst, boxes, (1440, 720), margin=1.05))
    if "lod" in groups:
        picks = [b["rows"][0]["wood"] for b in layout["buildings"]] + [layout["beacons"][1]]
        lod = []
        for n in picks:
            inst, boxes = lineup([info[n]], figure=False, bar=False)
            lod.append((n, inst, boxes))
        inst, boxes = lineup([info[n] for n in layout["marks"][0]], gap=2.0, figure=False, bar=False)
        lod.append(("marks-a", inst, boxes))
        for n, inst, boxes in lod:
            base = framed("", inst, boxes, (640, 640), margin=1.06)
            levels = max(info[i["model"]]["levels"] for i in inst)
            for k in range(levels):
                # true size: a level-k voxel (2^k / 16 of a world voxel) covers NORMAL_PX_1080 px
                px_per_cell = NORMAL_PX_1080 * C / (1 << k)
                side = max(16, int(round(base["across"] * px_per_cell / 2)) * 2)
                s = dict(base, name=f"lod/{n}-true-{k}.png", size=[side, side], level=None, target_px=NORMAL_PX_1080)
                flat.append(s)
                flat.append(dict(base, name=f"lod/{n}-same-{k}.png", level=k))
    if "camps" in groups:
        for k, (make, _) in enumerate(layout["makes"]):
            inst, boxes = camp(layout, info, make, k)
            shot = framed(f"camp/camp-{make}.png", inst, boxes, (2560, 1440), level=None, margin=1.0, pitch=38)
            shot["target_px"] = NORMAL_PX_1080 * 1440 / 1080
            camps.append(shot)
    if "film" in groups:
        inst, boxes = camp(layout, info, "wood", 1)
        wide = framed("", inst, boxes, (1920, 1080), margin=0.98, pitch=34)
        # from the whole camp to the workbench's top and back: the focus and the distance both move
        far, near = [wide["across"]] + wide["focus"], [15, 63.5, 3.5, 28.5]
        camps.append({"name": "camp-wood-zoom.mp4", "size": [1920, 1080], "focus": wide["focus"], "yaw": 30, "pitch": 34, "fov": FOV, "fps": 60,
                      "keys": [[0] + far, [1.0] + far, [5.5] + near, [7.0] + near, [11.5] + far, [12.0] + far],
                      "level": None, "target_px": NORMAL_PX_1080, "instances": inst})
    stages = []
    if flat:
        stages.append({"world": [160, 32, 160], "plants": [], "shots": flat})
    if camps:
        stages.append({"world": [128, 48, 112], "plants": PLANTS, "shots": camps})
    with open(out, "w") as f:
        json.dump({"stages": stages}, f, indent=1)
    print(out, sum(len(s["shots"]) for s in stages), "shots")


if __name__ == "__main__":
    main()
