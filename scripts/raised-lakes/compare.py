#!/usr/bin/env python3
"""RAISED-LAKES parity report over parity.sh's folder: base vs tip under each pre-roll
("simulate", "direct"), per preset. world.bin is compared past its config document (postcard:
schema, then the config's CBOR as length-prefixed bytes, then the state): the state byte for byte,
the config document too (a world that declares no raised lake writes no new key, so it must match);
flora.bin, fauna.bin, the minute file and census.csv (timing columns dropped) byte for byte."""
import csv
import os
import subprocess
import sys

R = sys.argv[1]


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
            out.append(f"config doc differs ({len(wa[1])} vs {len(wb[1])} B)")
    for f in ("flora.bin", "fauna.bin", "minute"):
        x, y = raw(f"{a}/{f}"), raw(f"{b}/{f}")
        if x is None or y is None:
            out.append(f"{f} missing")
        elif x != y:
            out.append(f"{f} differs")
    if table(f"{a}/census.csv") != table(f"{b}/census.csv"):
        out.append("census csv differs")
    return "=" if not out else "DIFF: " + "; ".join(out)


names = sorted(os.listdir(f"{R}/base-sim")) if os.path.isdir(f"{R}/base-sim") else []
print("preset | simulate: base vs tip | direct: base vs tip")
same = 0
for n in names:
    s = diff(f"{R}/base-sim/{n}", f"{R}/tip-sim/{n}")
    d = diff(f"{R}/base-direct/{n}", f"{R}/tip-direct/{n}")
    same += (s == "=") + (d == "=")
    print(f"{n} | {s} | {d}")
print(f"identical: {same}/{2 * len(names)}")
