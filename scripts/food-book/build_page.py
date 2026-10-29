#!/usr/bin/env python3
"""FOOD-BOOK page: inline the food book's data and budget.js into page.html.

    python3 -I scripts/food-book/build_page.py [DATA_DIR] [OUT_HTML]

DATA_DIR holds budget.json, knobs.json, runs.json, yardsticks.json and budget.js (from
regenerate.sh); OUT_HTML defaults to DATA_DIR/food-book.html. The page is one self-contained file.
"""
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
DEFAULT_DATA = Path("/home/wrysk/wryskware/cubarium/runs/food-book-2026-10-29")


def main():
    data_dir = Path(sys.argv[1]) if len(sys.argv) > 1 else DEFAULT_DATA
    out = Path(sys.argv[2]) if len(sys.argv) > 2 else data_dir / "food-book.html"
    budget = json.loads((data_dir / "budget.json").read_text())
    knobs = json.loads((data_dir / "knobs.json").read_text())
    runs = json.loads((data_dir / "runs.json").read_text())
    yard = json.loads((data_dir / "yardsticks.json").read_text())

    # Knobs: every path a budget formula reads, plus each species' own rows and the shared fauna rows.
    used = {v["path"] for sp in budget["species"] for v in sp["inputs"].values() if v.get("path")}
    codes = [sp["species"] for sp in budget["species"]]
    keep = []
    for r in knobs["rows"]:
        p = r["path"]
        if p in used or any(p.startswith(f"fauna.founders.{c}.") for c in codes) or p.startswith(("fauna.predation.", "fauna.life.")):
            keep.append({k: r.get(k) for k in ("path", "species", "value", "unit", "range", "what")})
    for sp in budget["species"]:
        sp.pop("probes", None)  # law checks for the parity test; the page never shows them

    data = {
        "budget": budget,
        "knobs": {"params_file": knobs.get("params_file"), "rows": keep},
        "runs": {k: runs[k] for k in ("groups", "hours", "units", "sources", "measured_vs_budget", "budget_inputs", "vh512")},
        "yard": yard,
    }
    blob = json.dumps(data, separators=(",", ":"), allow_nan=False).replace("</", "<\\/")
    js = (data_dir / "budget.js").read_text()
    js = re.sub(r"^export\s+", "", js, flags=re.M)
    page = (HERE / "page.html").read_text()
    page = page.replace("__FOOD_BOOK_DATA__", blob).replace("/*__BUDGET_JS__*/", js)
    out.write_text(page)
    print(f"wrote {out} ({out.stat().st_size / 1e6:.2f} MB; {len(keep)} settings rows)")


if __name__ == "__main__":
    main()
