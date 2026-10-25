#!/usr/bin/env python3
"""FOUNDING-FAST-B parity report over parity.sh's folder: base vs base2 (is the run deterministic),
base vs tip with water_preroll = "simulate" (the parity), and the tip's "direct" founding of
each preset (accepted, its founding time, the founded lake). world.bin is compared past its
config document (postcard: schema, then the config's CBOR as length-prefixed bytes, then the
state): the state byte for byte, the config document only reported, since the tip's carries the
new [world.founding] table."""
import csv
import os
import re
import subprocess
import sys

R = sys.argv[1]
ARMS = ("base", "tip", "base2", "direct")


def raw(path):
    try:
        data = open(path, "rb").read()
    except OSError:
        return None
    if data[:4] == b"\x28\xb5\x2f\xfd":
        data = subprocess.run(["zstd", "-dcq"], input=data, capture_output=True, check=True).stdout
    return data


def varint(b, i):
    n = s = 0
    while True:
        x = b[i]; i += 1
        n |= (x & 0x7F) << s; s += 7
        if x < 0x80:
            return n, i


def world_parts(path):
    b = raw(path)
    if b is None:
        return None
    schema, i = varint(b, 0)
    n, i = varint(b, i)
    return schema, b[i:i + n], b[i + n:]


def table(path):
    try:
        rows = list(csv.reader(open(path)))
    except OSError:
        return None
    keep = [i for i, h in enumerate(rows[0]) if not h.endswith("_ms")] if rows else []
    return [[r[i] if i < len(r) else "" for i in keep] for r in rows]


def diff(a, b):
    out = []
    wa, wb = world_parts(f"{a}/world.bin"), world_parts(f"{b}/world.bin")
    if wa is None or wb is None:
        out.append("world.bin missing")
    else:
        if wa[0] != wb[0] or wa[2] != wb[2]:
            out.append(f"world state differs ({len(wa[2])} vs {len(wb[2])} B)")
        if wa[1] != wb[1]:
            out.append(f"(config doc {len(wa[1])} vs {len(wb[1])} B{', +[world.founding]' if b'water_preroll' in wb[1] and b'water_preroll' not in wa[1] else ''})")
    for f in ("flora.bin", "fauna.bin", "minute"):
        x, y = raw(f"{a}/{f}"), raw(f"{b}/{f}")
        if x is None or y is None:
            out.append(f"{f} missing")
        elif x != y:
            out.append(f"{f} differs")
    ta, tb = table(f"{a}/census.csv"), table(f"{b}/census.csv")
    if ta != tb:
        out.append("census csv differs")
    state = [o for o in out if not o.startswith("(config")]
    return ("=" if not state else "DIFF: " + "; ".join(state)) + "".join(" " + o for o in out if o.startswith("(config"))


names = sorted(os.listdir(f"{R}/base")) if os.path.isdir(f"{R}/base") else []
print("preset | base vs base2 | base vs tip(simulate) | tip direct: verdict, founding, lake at min 0")
same = 0
for n in names:
    d = lambda a: f"{R}/{a}/{n}"
    det, par = diff(d("base"), d("base2")), diff(d("base"), d("tip"))
    same += par.startswith("=")
    err = open(f"{d('direct')}/census.err", errors="replace").read() if os.path.exists(f"{d('direct')}/census.err") else ""
    verdict = "rejected: " + m.group(1) if (m := re.search(r"terrain rejected: (.*)", err)) else (
        "accepted" if re.search(r"scene:.*\baccepted\)", err) else ("NOT accepted" if "NOT accepted" in err else "?"))
    kept = len(re.findall(r"kept, though short|was asked for, so it is kept", err))
    timing = re.search(r"founded in ([\d.]+) s", err)
    rows = table(f"{d('direct')}/census.csv") or [[]]
    head = rows[0]
    lake = {h: rows[1][i] for i, h in enumerate(head) if h in ("lake_level_v", "lake_m3", "lake_m2")} if len(rows) > 1 else {}
    print(f"{n} | {det} | {par} | {verdict}{f' ({kept} short warning)' if kept else ''}, "
          f"{timing.group(1) + ' s' if timing else '?'}, {lake}{', PANIC' if 'panicked' in err else ''}")
print(f"\nparity: {same} of {len(names)} presets byte-identical under simulate")
