"""GROUNDCOVER-4 sheets: main (stands) | branch (field as tufts), same seed and minute.

compose.py WET_DIR DRY_DIR DEST

Per scene, the window the capture tool scored highest in the branch's field
(regions.txt), cropped from both arms at that minute, zoomed x3, side by side under a
header band; plus a full-raster sheet per still (main over branch)."""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

wet, dry, dest = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
dest.mkdir(parents=True, exist_ok=True)
try:
    big = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", 44)
    mid = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", 34)
except OSError:
    big = ImageFont.load_default(size=44)
    mid = ImageFont.load_default(size=34)
BG = (16, 16, 24)


def regions(run):
    out = {}
    for line in (run / "regions.txt").read_text().splitlines():
        m, name, col, row, w, h, score = line.split()
        out[(m, name)] = (int(col), int(row), int(w), int(h), float(score))
    return out


def panel(img, text):
    band = 56
    c = Image.new("RGB", (img.width, img.height + band), BG)
    c.paste(img, (0, band))
    ImageDraw.Draw(c).text((12, 8), text, fill=(255, 255, 255), font=mid)
    return c


def sheet(title, a, b, out, side=True):
    pa, pb = panel(a, "MAIN - stands"), panel(b, "BRANCH - field as tufts")
    gap, band = 16, 80
    if side:
        w, h = pa.width + gap + pb.width, max(pa.height, pb.height) + band
    else:
        w, h = max(pa.width, pb.width), pa.height + gap + pb.height + band
    s = Image.new("RGB", (w, h), (0, 0, 0))
    ImageDraw.Draw(s).rectangle((0, 0, w, band), fill=BG)
    ImageDraw.Draw(s).text((16, 14), title, fill=(255, 230, 140), font=big)
    s.paste(pa, (0, band))
    s.paste(pb, (pa.width + gap, band) if side else (0, band + pa.height + gap))
    s.save(out)
    print("wrote", out)


def crop_pair(run, m, rect, zoom=3):
    col, row, w, h, _ = rect
    ims = []
    for arm in ("a", "b"):
        im = Image.open(run / arm / f"m{m}.png").convert("RGB")
        x0, y0 = max(0, col), max(0, row)
        c = im.crop((x0, y0, min(im.width, x0 + w), min(im.height, y0 + h)))
        ims.append(c.resize((c.width * zoom, c.height * zoom), Image.NEAREST))
    return ims


scenes = []
rw, rd = regions(wet), regions(dry)
wet_m = sorted({m for m, _ in rw}, key=float)
dry_m = sorted({m for m, _ in rd}, key=float)
# Wet run: the meadow, the pad under trees and the grazed lawn at its last still.
m = wet_m[-1]
for name, what in (("meadow", "a meadow"), ("pad-under-trees", "a pad under trees"), ("grazed-lawn", "a grazed lawn")):
    a, b = crop_pair(wet, m, rw[(m, name)])
    sheet(f"{what}  -  seed 1, minute {m}", a, b, dest / f"groundcover-{name}-m{m}.png")
# Dry run: the still with the most cured cover, then the same window at every dry still.
brown = max(dry_m, key=lambda m: rd[(m, "dry-brown")][4])
rect = rd[(brown, "dry-brown")]
for m in dry_m:
    a, b = crop_pair(dry, m, rect)
    sheet(f"dry season  -  seed 1, minute {m}" + ("  (most cured)" if m == brown else ""), a, b,
          dest / f"groundcover-dry-brown-m{m}.png")
# Full rasters, main over branch, at each still.
for run, ms, tag in ((wet, wet_m, "wet"), (dry, dry_m, "dry")):
    for m in ms:
        a = Image.open(run / "a" / f"m{m}.png").convert("RGB")
        b = Image.open(run / "b" / f"m{m}.png").convert("RGB")
        sheet(f"whole world ({tag} run)  -  seed 1, minute {m}", a, b, dest / f"groundcover-full-{tag}-m{m}.png", side=False)
