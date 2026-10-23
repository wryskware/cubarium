#!/usr/bin/env python3
"""CORE compare.py arm A's save/CSV rules, failing on missing or changed data."""
import csv
from pathlib import Path
import sys

root = Path(sys.argv[1]) / "parity"
presets = sorted(p.name for p in (root / "base").iterdir() if p.is_dir())
assert len(presets) == 9, f"missing strip presets: {len(presets)}/9"


def stable_csv(path):
    with path.open(newline="") as stream:
        rows = list(csv.reader(stream))
    assert len(rows) > 1, f"empty census: {path}"
    keep = [i for i, name in enumerate(rows[0]) if not name.endswith("_ms")]
    return [[row[i] for i in keep] for row in rows]


for preset in presets:
    base = root / "base" / preset
    for arm in ("tip", "base2"):
        other = root / arm / preset
        for name in ("world.bin", "flora.bin", "fauna.bin", "minute"):
            assert (base / name).read_bytes() == (other / name).read_bytes(), f"{preset} {arm} {name} differs"
        assert stable_csv(base / "census.csv") == stable_csv(other / "census.csv"), f"{preset} {arm} CSV differs"
    print(f"{preset}: base=tip=base2 byte-identical saves and stable CSV")
print(f"PASS: {len(presets)}/9 strip presets ABA")
