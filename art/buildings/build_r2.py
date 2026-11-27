"""Write every round 2 candidate as a fine `.fvx` (7.8125 mm voxels, 5 levels), with the palette.

    python3 art/buildings/build_r2.py OUT_DIR [NAME ...]

writes OUT_DIR/<name>.fvx (FVX1, the fine path's file), OUT_DIR/palette.json (each material
name's sRGB and whether it glows), OUT_DIR/models.json (the names, the capture's model list) and
OUT_DIR/info.json (each model's subject, make, idea, round 1 parent, size and voxel count, and
the sheets' layout). With NAMEs, only those models are rebuilt (the rest keep their files and their
entries in info.json; a model with no entry yet is built).
"""

import json
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import designs_r2 as D  # noqa: E402
from finelib import ruler, write_palette  # noqa: E402


def main():
    out = sys.argv[1]
    only = set(sys.argv[2:])
    os.makedirs(out, exist_ok=True)
    info_path = os.path.join(out, "info.json")
    old = {}
    if only and os.path.exists(info_path):
        old = {i["name"]: i for i in json.load(open(info_path))["models"]}
    infos = []

    def emit(m):
        t0 = time.time()
        i = m.info()
        i["bytes"] = m.write_fvx(os.path.join(out, f"{m.name}.fvx"))
        infos.append(i)
        print(f"{m.name:18s} {i['size_voxels'][0]:3d}x{i['size_voxels'][1]:3d}x{i['size_voxels'][2]:3d} voxels "
              f"({i['size_m'][0]:.2f} x {i['size_m'][1]:.2f} x {i['size_m'][2]:.2f} m, "
              f"{i['world_cells'][0]}x{i['world_cells'][1]}x{i['world_cells'][2]} cells)  {i['voxels']:7d} set  {time.time() - t0:.1f} s", flush=True)

    def want(maker, names):
        """Build a maker's models unless none of its names is asked for (then keep the old)."""
        if only and not (only & set(names)) and all(n in old for n in names):
            for n in names:
                infos.append(old[n])
            return
        made = maker()
        for m in made if isinstance(made, list) else [made]:
            emit(m)

    layout = {"makes": D.MAKES, "buildings": [], "beacons": [], "marks": []}
    for key, title, footprint, rows in D.BUILDINGS:
        b = {"key": key, "title": title, "footprint": footprint, "rows": []}
        for r, row in enumerate(rows):
            letter = "abcdef"[r]
            names = {make: f"{key}-{make}-{letter}" for make in row}
            for make, maker in row.items():
                want(maker, [names[make]])
            b["rows"].append(names)
        layout["buildings"].append(b)
    for k, maker in enumerate(D.BEACONS):
        name = f"beacon-{'abc'[k]}"
        want(maker, [name])
        layout["beacons"].append(name)
    for k, maker in enumerate(D.MARKS):
        names = [f"marks-{'abc'[k]}-{job}" for job in ("dig", "fell", "gather")]
        want(maker, names)
        layout["marks"].append(names)
    r = ruler()
    r.write_fvx(os.path.join(out, "ruler.fvx"))
    names = [i["name"] for i in infos]
    assert len(names) == len(set(names)), "duplicate model names"
    write_palette(os.path.join(out, "palette.json"))
    with open(os.path.join(out, "models.json"), "w") as f:
        json.dump(names + ["ruler"], f)
    with open(info_path, "w") as f:
        json.dump({"models": infos, "layout": layout}, f, indent=1)


if __name__ == "__main__":
    main()
