"""The editor's saved card and the world it founded, with readable header labels."""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

out = Path(sys.argv[1])
font = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", 56)
sheet = Image.new("RGB", (3840, 1200), "#100632")
for i, (name, title) in enumerate([
    ("a-saved-map-card", "New world · map saved by the Map Editor"),
    ("b-founded-world", "Living world · founded on that saved terrain"),
]):
    with Image.open(out / (name + ".png")) as picture:
        assert picture.size == (1920, 1080)
        sheet.paste(picture.convert("RGB"), (1920 * i, 120))
    ImageDraw.Draw(sheet).text((1920 * i + 30, 27), title, font=font, fill="#F7F0FF")
sheet.save(out / "comparison-sheet.png")
print("SHEET", out / "comparison-sheet.png")
