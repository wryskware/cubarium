"""The Veilhound candidate's pictures.

    python3 sheets.py jobs      # writes work/jobs-<group>.json (model, mane, face, individuals, game)
    blender -b --factory-startup --python render.py -- work/jobs-<group>.json     (each group; run.sh)
    python3 sheets.py compose   # writes the five standard sheets beside the models

`VEILHOUND_PER_WORLD` picks the voxel, as in build.py (16: this folder; else per-world-N/). The registered comparisons are composed by review.py.
"""

import json
import os
import sys

from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
PER_WORLD = int(os.environ.get("VEILHOUND_PER_WORLD", "16"))
OUT = HERE if PER_WORLD == 16 else os.path.join(HERE, f"per-world-{PER_WORLD}")
WORK = os.path.join(OUT, "work")
LABEL = "veilhound"
WORLD_M = 0.125
VOX_MM = 125.0 / PER_WORLD
FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
FONT_PLAIN = "/usr/share/fonts/TTF/DejaVuSans.ttf"

GROUND = (20, 10, 60)        # the art direction's deep indigo, #140A3C
PANEL = (27, 17, 76)
BAND = (46, 30, 120)
INK = (236, 230, 255)
DIM = (170, 160, 215)

SAMPLES = 64
PPM = 380                    # the model sheet, the mane sheet: pixels a metre
FACE_PPM = 1400

IND_PPM = 300
GAME_PPM = 8 / WORLD_M       # 8 px a game voxel
ZOOM = 4


def font(size, bold=True):
    return ImageFont.truetype(FONT if bold else FONT_PLAIN, size)


def glb(name, work=False):
    return os.path.join(WORK if work else OUT, f"{LABEL}-{name}.glb")


def stats():
    with open(os.path.join(WORK, "stats.json")) as fh:
        return json.load(fh)


# --- what to render -------------------------------------------------------------------------------
MODEL_VIEWS = [("game", "the game's camera: 45° down, three-quarter", 900), ("side", "side", 900),
               ("front", "front", 300), ("top", "from straight above", 900)]
MODEL_ROWS = [("young-standing", "STANDING on six"), ("young-upright", "UPRIGHT (alert, looking far, fighting)")]
MODEL_H = 760
MANE = [(0.0, "young-standing", "young-upright", False), (0.33, "mane-033-standing", "mane-033-upright", True),
        (0.66, "mane-066-standing", "mane-066-upright", True), (1.0, "old-standing", "old-upright", False)]
MANE_W, MANE_H = 900, (420, 660)
FACE = [  # key, model, in work/, view, label, w, h, px a metre
    ("front", "young-standing", False, "front", "front", 800, 640, FACE_PPM),
    ("three", "young-standing", False, [45, 10], "three-quarter", 1050, 640, FACE_PPM),
    ("side", "young-standing", False, "side", "side", 1090, 640, FACE_PPM),
    ("open-front", "young-standing-mouth-open", False, "front", "mouth open: front", 800, 640, FACE_PPM),
    ("open-three", "young-standing-mouth-open", False, [62, 6], "mouth open: three-quarter", 960, 640, FACE_PPM),
    ("lobes-2", "young-standing", False, [52, 42], "veil: TWO lobes (the leaning)", 560, 640, 720),
    ("lobes-3", "three-lobed-standing", True, [52, 42], "veil: THREE lobes (the switch)", 560, 640, 720),
]
IND_W, IND_H = 700, 600
GAME_TILE = {"game": (160, 128), "side": (160, 104)}
GAME_COLS = [("young-standing", "fine", "STANDING, the model reduced"), ("young-standing", "level", "STANDING, as 62.5 mm voxels (4 px)"),
             ("young-upright", "fine", "UPRIGHT, the model reduced"), ("young-upright", "level", "UPRIGHT, as 62.5 mm voxels (4 px)"),
             ("coarse-125", "coarse", "TODAY'S coarse model (125 mm)")]


def game_glb(model, kind):
    if kind == "fine":
        return glb(model)
    return glb(f"{model}-level-62mm" if kind == "level" else model, True)


def jobs():
    groups = {"model": [], "mane": [], "face": [], "individuals": [], "game": []}
    for model, _ in MODEL_ROWS:
        for view, _, w in MODEL_VIEWS:
            groups["model"].append({"glb": glb(model), "out": f"{WORK}/model-{model}-{view}.png", "view": view,
                                    "px_per_m": PPM, "w": w, "h": MODEL_H, "samples": SAMPLES})
    for m, standing, upright, work in MANE:
        groups["mane"].append({"glb": glb(standing, work), "out": f"{WORK}/mane-{standing}.png", "view": "side",
                               "px_per_m": PPM, "w": MANE_W, "h": MANE_H[0], "samples": SAMPLES})
        groups["mane"].append({"glb": glb(upright, work), "out": f"{WORK}/mane-{upright}.png", "view": "three",
                               "px_per_m": PPM, "w": MANE_W, "h": MANE_H[1], "samples": SAMPLES})
    # The full animal stays in frame behind the head. Use the head's projected
    # bounds to keep both swept tips in every close-up at the stated pixel scale.
    from trace import axes_for
    import numpy as np
    head_points={}
    for name in ('young-standing','young-standing-mouth-open'):
        with np.load(glb(name)[:-4]+'.bones.npz') as data:
            ids=[i for i,n in enumerate(data['names']) if n=='head' or n.startswith(('lip.','veil.'))]
            head_points[name]=(np.argwhere(np.isin(data['bone'],ids))+data['lo']+.5)*float(data['voxel_m'])
    for key, model, work, view, _, w, h, ppm in FACE:
        angles={'front':(90,2),'side':(0,0)}[view] if isinstance(view,str) else view
        axes=axes_for(*angles)
        uv=head_points.get(model,head_points['young-standing'])@axes.T
        centre=axes.T@((uv.min(0)+uv.max(0))*.5+[0,.007])
        if view == "front":
            centre[2] = 0.0
        groups["face"].append({"glb": glb(model, work), "out": f"{WORK}/face-{key}.png", "view": view, "centre": centre.tolist(),
                               "px_per_m": ppm, "w": w, "h": h, "samples": SAMPLES})
    axes = axes_for(38, 45)
    uv = head_points["young-standing"] @ axes.T
    centre = axes.T @ ((uv.min(0) + uv.max(0)) / 2)
    groups["face"].append({"glb": glb("young-standing"), "out": f"{WORK}/face-game.png",
                           "view": "game", "centre": centre.tolist(), "px_per_m": GAME_PPM,
                           "w": 48, "h": 48, "samples": 256, "filter": "box"})
    for key in "abcde":
        groups["individuals"].append({"glb": glb(f"individual-{key}", True), "out": f"{WORK}/individual-{key}.png", "view": "game",
                                      "px_per_m": IND_PPM, "w": IND_W, "h": IND_H, "samples": SAMPLES})
    for view, (w, h) in GAME_TILE.items():
        for model, kind, _ in GAME_COLS:
            groups["game"].append({"glb": game_glb(model, kind), "out": f"{WORK}/game-{model}-{kind}-{view}.png", "view": view,
                                   "px_per_m": GAME_PPM, "w": w, "h": h, "samples": 256, "filter": "box"})
    for name, j in groups.items():
        with open(os.path.join(WORK, f"jobs-{name}.json"), "w") as fh:
            json.dump(j, fh, indent=1)
        print(name, len(j), "pictures")


# --- drawing ----------------------------------------------------------------------------------------
def over(path, colour=PANEL):
    im = Image.open(path).convert("RGBA")
    bg = Image.new("RGBA", im.size, colour + (255,))
    return Image.alpha_composite(bg, im).convert("RGB")


def scale_bar(d, x, y, px, text, f):
    d.rectangle([x, y, x + px, y + 7], fill=INK)
    d.rectangle([x, y - 8, x + 2, y + 15], fill=INK)
    d.rectangle([x + px - 2, y - 8, x + px, y + 15], fill=INK)
    d.text((x + px + 14, y - 12), text, font=f, fill=INK)


def header(im, title, lines, bar=None):
    d = ImageDraw.Draw(im)
    W = im.size[0]
    d.rectangle([0, 0, W, 170 + 34 * max(0, len(lines) - 2)], fill=BAND)
    d.text((28, 14), title, font=font(68), fill=INK)
    for i, line in enumerate(lines):
        d.text((30, 96 + 34 * i), line, font=font(26, i == 0), fill=INK)
    if bar:
        px, text = bar
        scale_bar(d, W - px - 400, 52, px, text, font(26))
    return d


def voxel_text():
    return f"voxel {VOX_MM:.4g} mm (125 mm ÷ {PER_WORLD})"


def size_text(s, name):
    x, y, z = s["models"][name]["size_voxels_xyz"]
    mx, my, mz = s["models"][name]["size_m_xyz"]
    return f"{mx:.2f} × {my:.2f} × {mz:.2f} m, length × height × width ({x} × {y} × {z} voxels)"


def model_sheet():
    s = stats()
    gap, left, head, colhead, rowhead = 16, 16, 170, 46, 54
    widths = [w for _, _, w in MODEL_VIEWS]
    W = left + sum(widths) + gap * len(widths)
    H = head + colhead + len(MODEL_ROWS) * (rowhead + MODEL_H + gap) + 8
    im = Image.new("RGB", (W, H), GROUND)
    d = header(im, "VEILHOUND  model, young adult",
               [f"{voxel_text()}; standing {size_text(s, 'young-standing')}; upright {size_text(s, 'young-upright')}",
                "one skeleton, two sets of joint angles; every panel at the same scale"],
               (round(PPM * WORLD_M), "one game voxel, 12.5 cm"))
    xs = [left + sum(widths[:c]) + gap * c for c in range(len(widths))]
    for c, (_, title, _) in enumerate(MODEL_VIEWS):
        d.text((xs[c] + 8, head + 8), title, font=font(26), fill=DIM)
    for r, (model, big) in enumerate(MODEL_ROWS):
        y = head + colhead + r * (rowhead + MODEL_H + gap)
        d.text((left + 6, y + 2), big, font=font(40), fill=INK)
        for c, (view, _, w) in enumerate(MODEL_VIEWS):
            im.paste(over(f"{WORK}/model-{model}-{view}.png"), (xs[c], y + rowhead))
            scale_bar(d, xs[c] + 16, y + rowhead + MODEL_H - 28, round(PPM * WORLD_M), "12.5 cm", font(18))
    out = os.path.join(OUT, f"{LABEL}-model-sheet.png")
    im.save(out)
    print(out, im.size)


def mane_sheet():
    gap, left, head, colhead, rowhead = 16, 16, 170, 60, 50
    W = left + len(MANE) * (MANE_W + gap)
    H = head + colhead + sum(MANE_H) + 2 * (rowhead + gap) + 8
    im = Image.new("RGB", (W, H), GROUND)
    d = header(im, "VEILHOUND  mane and beard, one number",
               [f"0 = young adult (none) … 1 = the full old animal; {voxel_text()}",
                "belly-coloured fur: a fringe of hanging locks on the back and outer side of the front limbs (midway down the upper limb to the wrist, longer toward the wrist); a layered beard along the throat and longer locks at the upper chest"],
               (round(PPM * WORLD_M), "one game voxel, 12.5 cm"))
    for c, (m, standing, upright, _) in enumerate(MANE):
        x = left + c * (MANE_W + gap)
        d.text((x + 8, head + 6), f"mane {m:g}", font=font(44), fill=INK)
        y = head + colhead
        for r, (name, title) in enumerate(((standing, "standing, side"), (upright, "upright, three-quarter front"))):
            d.text((x + 8, y + 8), title, font=font(26), fill=DIM)
            im.paste(over(f"{WORK}/mane-{name}.png"), (x, y + rowhead))
            y += rowhead + MANE_H[r] + gap
    out = os.path.join(OUT, f"{LABEL}-mane-sheet.png")
    im.save(out)
    print(out, im.size)


def face_sheet():
    s = stats()
    gap, left, head, lab = 16, 16, 170, 52
    rows = [FACE[:3], FACE[3:]]
    W = left + max(sum(f[5] + gap for f in row) for row in rows) + 400
    H = head + sum(lab + max(f[6] for f in row) + gap for row in rows) + 8
    im = Image.new("RGB", (W, H), GROUND)
    t = s["models"]["young-standing-mouth-open"].get("teeth", {})
    d = header(im, "VEILHOUND  face",
               [f"{voxel_text()}; close-ups at {FACE_PPM * VOX_MM / 1000:.3g} px a voxel; no fangs; eyes round and wide open",
                f"open mouth: {t.get('count', '?')} teeth on one golden-angle spiral down the funnel, {t.get('length_mm', ['?', '?'])[0]} mm deep inside growing to "
                f"{t.get('length_mm', ['?', '?'])[1]} mm at the rim ({t.get('drawn', '?')} of them catch a voxel at this size)"],
               (round(FACE_PPM * 0.05), "5 cm"))
    x = left + sum(f[5] + gap for f in rows[0])
    d.text((x + 8, head + 8), "Game camera · 45° down", font=font(26), fill=INK)
    game = over(f"{WORK}/face-game.png")
    im.paste(game, (x + 8, head + lab + 12))
    d.text((x + 64, head + lab + 15), "True size · 64 px/m", font=font(22, False), fill=DIM)
    im.paste(game.resize((game.width * 8, game.height * 8), Image.Resampling.NEAREST), (x + 8, head + lab + 78))
    d.text((x + 8, head + lab + 474), "Same pixels ×8", font=font(22, False), fill=DIM)
    y = head
    for row in rows:
        x = left
        for key, _, _, _, title, w, h, ppm in row:
            d.text((x + 8, y + 8), title, font=font(30), fill=INK)
            im.paste(over(f"{WORK}/face-{key}.png"), (x, y + lab))
            x += w + gap
        y += lab + max(f[6] for f in row) + gap
    out = os.path.join(OUT, f"{LABEL}-face-sheet.png")
    im.save(out)
    print(out, im.size)


def individuals_sheet():
    s = stats()
    gap, left, head, lab = 16, 16, 170, 84
    W = left + 5 * (IND_W + gap)
    H = head + lab + IND_H + gap + 8
    im = Image.new("RGB", (W, H), GROUND)
    d = header(im, "VEILHOUND  five individuals",
               [f"the violet family (flank, back, rosettes, dark lower legs) turned a little round the colour wheel per individual; {voxel_text()}",
                "the game's camera (45° down, three-quarter); mane values differ too"],
               (round(IND_PPM * WORLD_M), "one game voxel, 12.5 cm"))
    for c, key in enumerate("abcde"):
        x = left + c * (IND_W + gap)
        v = s["models"][f"individual-{key}"]
        d.text((x + 8, head + 6), f"{key.upper()}   mane {v['mane']:g}", font=font(34), fill=INK)
        d.text((x + 8, head + 48), f"hue {v['hue_deg']:+g}°, saturation ×{v['sat']:g}, brightness ×{v['val']:g}  →  flank {v['main']}",
               font=font(18, False), fill=DIM)
        im.paste(over(f"{WORK}/individual-{key}.png"), (x, head + lab))
    out = os.path.join(OUT, f"{LABEL}-individuals-sheet.png")
    im.save(out)
    print(out, im.size)


def game_sheet():
    s = stats()
    gap, left, head, colhead = 14, 16, 170, 44
    tw = GAME_TILE["game"][0]
    W = left + len(GAME_COLS) * (tw * ZOOM + gap)
    H = head + colhead + sum(40 + h + 10 + h * ZOOM + gap for _, (w, h) in GAME_TILE.items()) + 8
    im = Image.new("RGB", (W, H), GROUND)
    x, y, z = s["models"]["young-standing"]["size_world_voxels_xyz"]
    c = s["coarse"]["size_cells_xyz"]
    d = header(im, "VEILHOUND  at game size",
               [f"8 px a game voxel (12.5 cm). Small tile = true screen size; large tile = the same pixels ×{ZOOM}. {voxel_text()}.",
                f"standing: {x:g} × {y:g} × {z:g} game voxels (length × height × width); today's coarse model: {c[0]} × {c[1]} × {c[2]} cells. "
                "The 62.5 mm row is the fine chain's level at this zoom as I read it (ball fill, commonest colour), not a capture from the game."])
    for k, (_, _, title) in enumerate(GAME_COLS):
        d.text((left + k * (tw * ZOOM + gap) + 6, head + 8), title, font=font(24), fill=INK)
    yy = head + colhead
    for view, (w, h) in GAME_TILE.items():
        d.text((left + 6, yy + 4), "the game's camera (45° down)" if view == "game" else "side", font=font(26), fill=DIM)
        yy += 40
        for k, (model, kind, _) in enumerate(GAME_COLS):
            xx = left + k * (tw * ZOOM + gap)
            t = over(f"{WORK}/game-{model}-{kind}-{view}.png")
            im.paste(t, (xx, yy))
            d.text((xx + w + 10, yy + h // 2 - 10), "true size", font=font(18, False), fill=DIM)
            im.paste(t.resize((w * ZOOM, h * ZOOM), Image.NEAREST), (xx, yy + h + 10))
            bx, by = xx + 10, yy + h + 10 + h * ZOOM - 16
            d.rectangle([bx, by, bx + 8 * ZOOM, by + 4], fill=INK)
            d.text((bx + 8 * ZOOM + 8, by - 12), "12.5 cm", font=font(16, False), fill=INK)
        yy += h + 10 + h * ZOOM + gap
    out = os.path.join(OUT, f"{LABEL}-game-size.png")
    im.save(out)
    print(out, im.size)


def fit(im, w, h, colour=PANEL):
    """The picture scaled to fit a w x h cell, centred, on the panel colour."""
    im = im.convert("RGBA")
    k = min(w / im.size[0], h / im.size[1])
    im = im.resize((max(1, round(im.size[0] * k)), max(1, round(im.size[1] * k))), Image.LANCZOS)
    cell = Image.new("RGBA", (w, h), colour + (255,))
    cell.alpha_composite(im, ((w - im.size[0]) // 2, (h - im.size[1]) // 2))
    return cell.convert("RGB")


if __name__ == "__main__":
    what = sys.argv[1:] or ["compose"]
    if what == ["jobs"]:
        jobs()
    else:
        for name, fn in (("model", model_sheet), ("mane", mane_sheet), ("face", face_sheet),
                         ("individuals", individuals_sheet), ("game", game_sheet)):
            if what == ["compose"] or name in what:
                fn()
