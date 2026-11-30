"""Lay round 2's captures out as labelled sheets. Every label sits in a header band above its
pictures, never over them.

    python3 art/buildings/sheets_r2.py MODELS_DIR CAPTURE_DIR OUT_DIR

- sheet-<building>.png: the makes as columns (SHIP TECH, WOOD, STONE), candidates as rows.
- sheet-beacon.png, sheet-marks.png: the three ideas side by side.
- close-<building>.png, close-beacon.png, close-marks.png: the finest level, closer, front and back.
- sheet-lod.png: one model per subject at every level: at the true pixel size where that level
  is drawn, then every level at one size.
- sheet-camps.png and camp-<make>.png: the three camp scenes.
"""

import json
import os
import sys

from PIL import Image, ImageDraw, ImageFont

FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"
FONT_PLAIN = "/usr/share/fonts/TTF/DejaVuSans.ttf"
BG = (18, 9, 58)
INK = (236, 232, 250)
SOFT = (176, 168, 214)
GAP = 12


def font(size, bold=True):
    return ImageFont.truetype(FONT if bold else FONT_PLAIN, size)


def wrap(draw, text, f, width):
    lines, line = [], ""
    for word in text.split():
        t = (line + " " + word).strip()
        if draw.textlength(t, font=f) <= width or not line:
            line = t
        else:
            lines.append(line)
            line = word
    if line:
        lines.append(line)
    return lines


def cell(im, width, big, lines, big_size=56, small_size=24, pre=None, head_min=0):
    """A picture scaled to `width` under its own header band: an optional small line over a
    large label, then small lines."""
    im = im.convert("RGB")
    if im.width != width:
        im = im.resize((width, round(im.height * width / im.width)), Image.LANCZOS)
    fb, fs = font(big_size), font(small_size, False)
    probe = ImageDraw.Draw(Image.new("RGB", (8, 8)))
    wrapped = [w for line in lines for w in wrap(probe, line, fs, width - 32)]
    head = max(head_min, 14 + (small_size + 8 if pre else 0) + big_size + 12 + len(wrapped) * (small_size + 6) + 12)
    out = Image.new("RGB", (width, head + im.height), BG)
    d = ImageDraw.Draw(out)
    y = 14
    if pre:
        d.text((16, y), pre, font=font(small_size), fill=SOFT)
        y += small_size + 8
    d.text((16, y), big, font=fb, fill=INK)
    y += big_size + 12
    for w in wrapped:
        d.text((18, y), w, font=fs, fill=SOFT)
        y += small_size + 6
    out.paste(im, (0, head))
    return out, head


def spec(im, width, big, lines, **kw):
    """A cell to be drawn by `grid`, which gives a row's cells one band height."""
    return (im, width, big, lines, kw)


def grid(rows, title, out, notes=()):
    """Rows of cells (each a list of `spec`s), their bands one height a row so the pictures
    line up, under a title band."""
    drawn = []
    for row in rows:
        head = max(cell(*c[:4], **c[4])[1] for c in row)
        drawn.append([cell(*c[:4], head_min=head, **c[4])[0] for c in row])
    rows = drawn
    tf, nf = font(34), font(24, False)
    widths = [sum(c.width for c in row) + GAP * (len(row) + 1) for row in rows]
    W = max(widths)
    probe = ImageDraw.Draw(Image.new("RGB", (8, 8)))
    note_lines = [w for n in notes for w in wrap(probe, n, nf, W - 2 * GAP - 32)]
    top = 16 + 34 + 12 + len(note_lines) * 30 + 8
    H = top + sum(max(c.height for c in row) + GAP for row in rows)
    s = Image.new("RGB", (W, H), BG)
    d = ImageDraw.Draw(s)
    d.text((GAP + 16, 16), title, font=tf, fill=INK)
    y = 16 + 34 + 12
    for line in note_lines:
        d.text((GAP + 18, y), line, font=nf, fill=SOFT)
        y += 30
    y = top
    for row in rows:
        x = GAP
        for c in row:
            s.paste(c, (x, y))
            x += c.width + GAP
        y += max(c.height for c in row) + GAP
    s.save(out)
    print(out, s.size)


def dims(i):
    m, c = i["size_m"], i["world_cells"]
    return f"{m[0]:.2f} x {m[1]:.2f} x {m[2]:.2f} m (w x h x d); {c[0]} x {c[2]} world cells on the ground, {c[1]} high"


def main():
    models, cap, out = sys.argv[1:4]
    os.makedirs(out, exist_ok=True)
    data = json.load(open(os.path.join(models, "info.json")))
    info = {i["name"]: i for i in data["models"]}
    layout = data["layout"]
    makes = layout["makes"]
    pic = lambda *p: Image.open(os.path.join(cap, *p))
    have = lambda *p: os.path.exists(os.path.join(cap, *p))
    scale = "Beside each: a colonist-sized figure (1 m) and a 1 m bar in 0.25 m bands. Fine voxels 7.8 mm, drawn at the finest of 5 levels. Candidates: none is picked."

    for b in layout["buildings"]:
        if not all(have("panels", f"{n}.png") for row in b["rows"] for n in row.values()):
            continue
        rows, close = [], []
        for r, names in enumerate(b["rows"]):
            row, crow, brow = [], [], []
            for make, label in makes:
                if make not in names:
                    row.append(spec(Image.new("RGB", (960, 720), BG), 960, "", []))
                    crow.append(spec(Image.new("RGB", (1280, 960), BG), 1280, "", []))
                    brow.append(spec(Image.new("RGB", (1280, 960), BG), 1280, "", [], big_size=36))
                    continue
                i = info[names[make]]
                row.append(spec(pic("panels", f"{i['name']}.png"), 960, f"{label}  {'ABCDEF'[r]}", [i["title"] + ": " + i["idea"] + ".", dims(i), "From: " + i["parent"] + "."],
                                pre=None))
                if have("close", f"{i['name']}.png"):
                    crow.append(spec(pic("close", f"{i['name']}.png"), 1280, f"{label}  {'ABCDEF'[r]}", [i["title"] + ", front"]))
                    brow.append(spec(pic("close", f"{i['name']}-back.png"), 1280, f"{label}  {'ABCDEF'[r]}", [i["title"] + ", back"], big_size=36))
            rows.append(row)
            if crow:
                close += [crow, brow]
        grid(rows, f"{b['title']}: three makes, as fine voxel models. The sim's footprint today: {b['footprint']}.", os.path.join(out, f"sheet-{b['key']}.png"), [scale])
        if close:
            grid(close, f"{b['title']}: close-ups at the finest level (7.8 mm voxels).", os.path.join(out, f"close-{b['key']}.png"))

    if all(have("panels", f"{n}.png") for n in layout["beacons"]):
        row = [spec(pic("panels", f"{n}.png"), 960, f"{'ABC'[k]}  {info[n]['title']}", [info[n]["idea"] + ".", dims(info[n]), "From: " + info[n]["parent"] + "."])
               for k, n in enumerate(layout["beacons"])]
        grid([row], "Beacon (ship tech, set down by a drone): three ideas. The cyan light is the slot a job colour would take.", os.path.join(out, "sheet-beacon.png"), [scale])
        if all(have("close", f"{n}.png") for n in layout["beacons"]):
            row = [spec(pic("close", f"{n}.png"), 1280, f"{'ABC'[k]}  {info[n]['title']}", []) for k, n in enumerate(layout["beacons"])]
            grid([row], "Beacon: close-ups at the finest level (7.8 mm voxels).", os.path.join(out, "close-beacon.png"))
    if all(have("panels", f"marks-{l}.png") for l in "abc"):
        row = [spec(pic("panels", f"marks-{'abc'[k]}.png"), 1280, f"{'ABC'[k]}  {info[names[0]]['title']}",
                    ["dig / fell / gather, left to right. " + info[names[0]]["idea"] + ".", "From: " + info[names[0]]["parent"] + "."])
               for k, names in enumerate(layout["marks"])]
        grid([row], "Designation markers (dig here, fell this, gather here): three families.", os.path.join(out, "sheet-marks.png"), [scale])
        if all(have("close", f"marks-{l}.png") for l in "abc"):
            row = [spec(pic("close", f"marks-{'abc'[k]}.png"), 1280, f"{'ABC'[k]}  {info[names[0]]['title']}", ["dig / fell / gather"])
                   for k, names in enumerate(layout["marks"])]
            grid([row], "Designation markers: close-ups at the finest level (7.8 mm voxels).", os.path.join(out, "close-marks.png"))

    # LoD: per subject, the true-size strip then every level at one size
    lod_dir = os.path.join(cap, "lod")
    if os.path.isdir(lod_dir):
        subjects = sorted({f.rsplit("-true-", 1)[0] for f in os.listdir(lod_dir) if "-true-" in f},
                          key=lambda n: ["store", "bench", "rack", "latrine", "beacon", "marks"].index(n.split("-")[0]))
        rows = []
        for n in subjects:
            levels = sorted(int(f.rsplit("-", 1)[1][:-4]) for f in os.listdir(lod_dir) if f.startswith(n + "-true-"))
            true = [pic("lod", f"{n}-true-{k}.png").convert("RGB") for k in levels]
            h = max(t.height for t in true)
            strip = Image.new("RGB", (sum(t.width for t in true) + GAP * (len(true) - 1), h), BG)
            x = 0
            for t in true:
                strip.paste(t, (x, h - t.height))
                x += t.width + GAP
            title = info[n]["title"] if n in info else "Flag stakes"
            row = [spec(strip, strip.width, f"{title}: true size", ["Each level at the pixel size where the app's normal detail draws it (a drawn voxel covers 4 px at 1080 rows): "
                                                                     "levels 0 to 4, voxels 7.8, 15.6, 31, 62.5 and 125 mm. Unscaled pixels."], big_size=40)]
            for k in levels:
                row.append(spec(pic("lod", f"{n}-same-{k}.png"), 420, f"level {k}", [f"{125 / 16 * (1 << k):.1f} mm"], big_size=40))
            rows.append(row)
        grid(rows, "Level chain: one model per subject at every level (the fine path's downsampling, ball rule).", os.path.join(out, "sheet-lod.png"),
             ["Left: what the pick draws at each distance, at true size. Right: the same levels forced, all at one size, to compare shape and colour blocks."])

    camp_names = [(make, label) for make, label in makes if have("camp", f"camp-{make}.png")]
    if camp_names:
        what = {"tech": "beacon A (survey stake), markers A (flag stakes)", "wood": "beacon B (tripod pod), markers B (light brackets)",
                "stone": "beacon C (ground disc and beam), markers C (tokens)"}
        note = "Store, workbench, hunter's rack and latrine in one make, with a beacon and the three markers, three colonists and the 1 m bar. Levels picked as the app's normal detail picks them."
        row = []
        for make, label in camp_names:
            im = pic("camp", f"camp-{make}.png")
            c, _ = cell(im, im.width, f"{label} camp", [note, "With " + what[make] + "."], big_size=72, small_size=32)
            c.save(os.path.join(out, f"camp-{make}.png"))
            print(os.path.join(out, f"camp-{make}.png"), c.size)
            row.append(spec(im, 1600, f"{label} camp", ["With " + what[make] + "."]))
        grid([[r] for r in row], "Three camps, one per make, among the world's plants.", os.path.join(out, "sheet-camps.png"), [note])


if __name__ == "__main__":
    main()
