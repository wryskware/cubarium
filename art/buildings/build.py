"""Write every round 1 candidate as `.cvm` (0.125 m and 0.25 m), with coats and sizes.

    python3 art/buildings/build.py OUT_DIR

writes OUT_DIR/125/*.cvm, OUT_DIR/250/*.cvm (each with a manifest naming them as specimens),
OUT_DIR/coats.json, OUT_DIR/models.tsv and OUT_DIR/subjects.json (subject -> letter -> names,
the capture's panel list).
"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from designs import SUBJECTS, all_models  # noqa: E402
from voxlib import write_library  # noqa: E402


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else "build-models-out"
    groups = all_models()
    models = [m for _, _, ms in groups for m in ms]
    names = [m.name for m in models]
    assert len(names) == len(set(names)), "duplicate model names"
    write_library(models, out)
    titles = {k: t for k, t, _ in SUBJECTS}
    subjects = {}
    for key, letter, ms in groups:
        s = subjects.setdefault(key, {"title": titles[key], "designs": {}})
        s["designs"][letter] = {"models": [m.name for m in ms],
                                "label": ms[0].title.split(":")[0],
                                "idea": ms[0].idea}
    with open(os.path.join(out, "subjects.json"), "w") as f:
        json.dump(subjects, f, indent=1)
    for m in models:
        sx, sy, sz = m.size_cells()
        print(f"{m.name:18s} {sx:2d}x{sy:2d}x{sz:2d} cells  {len(m.cells):4d} voxels")


if __name__ == "__main__":
    main()
