"""Voxel authoring helpers for the colony's building models (BUILD-MODELS, 2026-11-26).

A model is a dict of integer cells (x, y, z) -> a part name. One cell is one 0.125 m voxel,
the world's own cell on the desktop config (`config/desktop/terrarium.toml`, voxel_m 0.125),
where a colonist stands 8 cells tall and 2 across.

Frame: the anchor (0, 0, 0) is the air cell just above the building's origin face (the sim's
`Building::origin`: a footprint's low-x, low-z corner; for the rack and the latrine the face
the colonist stands on). +y is up, the front faces -z (the shelter's doorway side, and the
side the rack's and latrine's colonist stands on), x runs left to right seen from the front.

The part names map onto the `.cvm` palette slots (`crates/cubarium/src/voxel/model.rs`,
`PALETTE`) through PARTS, and each slot's colour is the candidate's coat (COAT): the presenter
paints a model by its name's coat, as it paints the specimens (`colours::specimen_coat`).
"""

import json
import math
import struct
from collections import Counter

# Part name -> (palette slot written in the .cvm, coat colour sRGB, glows).
# Base colours follow the interim built looks (`voxel/present.rs` WALL_LOOK_SRGB: timber
# 8A5A3C, stone 9892A8, earth A87A40) so a model reads as made, like the walls; the lights use
# the world's cyan / magenta / one warm accent.
PARTS = {
    "timber":       ("a_main",     0x8A5A3C, False),
    "timber_dark":  ("a_dark",     0x5A3828, False),
    "timber_light": ("a_limb",     0xB07A50, False),
    "stone":        ("a_pale",     0x9892A8, False),
    "stone_dark":   ("a_mark",     0x625C7A, False),
    "earth":        ("a_foot",     0xA87A40, False),
    "earth_dark":   ("detritus",   0x7A5434, False),
    "fab":          ("a_head",     0xD6D2EA, False),
    "fab_dark":     ("a_eye",      0x3C3866, False),
    "metal":        ("teal",       0x6E7C9A, False),
    "hide":         ("a_membrane", 0xC89A72, False),
    "rope":         ("a_tendril",  0xD8BC8C, False),
    "cloth":        ("a_fruit",    0x9C3A7E, False),
    "cloth_light":  ("lilac",      0xC8A6E0, False),
    "wattle":       ("plum",       0x7A6244, False),
    "sack":         ("p0",         0xB8A07A, False),
    "glow_cyan":    ("a_lure",     0x48ECFF, True),
    "glow_magenta": ("magenta",    0xFF3AE8, True),
    "glow_warm":    ("warm",       0xFFA250, True),
    "glow_violet":  ("a_glow",     0x9A6CFF, True),
}

VOXEL_M = 0.125


class Model:
    def __init__(self, name, title, idea):
        self.name = name
        self.title = title
        self.idea = idea
        self.cells = {}

    # --- primitives ------------------------------------------------------------------
    def put(self, x, y, z, part):
        assert part in PARTS, part
        self.cells[(int(x), int(y), int(z))] = part

    def box(self, x0, y0, z0, x1, y1, z1, part):
        """Fill the inclusive box."""
        for x in range(min(x0, x1), max(x0, x1) + 1):
            for y in range(min(y0, y1), max(y0, y1) + 1):
                for z in range(min(z0, z1), max(z0, z1) + 1):
                    self.put(x, y, z, part)

    def shell(self, x0, y0, z0, x1, y1, z1, part, top=True, bottom=True):
        """The box's surface cells only."""
        for x in range(x0, x1 + 1):
            for y in range(y0, y1 + 1):
                for z in range(z0, z1 + 1):
                    edge = x in (x0, x1) or z in (z0, z1) or (top and y == y1) or (bottom and y == y0)
                    if edge:
                        self.put(x, y, z, part)

    def line(self, a, b, part):
        """A 6-connected run of cells from a to b (inclusive)."""
        (x0, y0, z0), (x1, y1, z1) = a, b
        n = max(abs(x1 - x0), abs(y1 - y0), abs(z1 - z0))
        for i in range(n + 1):
            t = i / n if n else 0
            self.put(round(x0 + (x1 - x0) * t), round(y0 + (y1 - y0) * t), round(z0 + (z1 - z0) * t), part)

    def disc(self, cx, y, cz, r, part, ring=False):
        """A disc (or a one-cell ring) in the horizontal plane, centred between cells when
        cx/cz are .5."""
        ri = int(math.ceil(r)) + 1
        for x in range(int(math.floor(cx - ri)), int(math.ceil(cx + ri)) + 1):
            for z in range(int(math.floor(cz - ri)), int(math.ceil(cz + ri)) + 1):
                d = math.hypot(x + 0.5 - cx, z + 0.5 - cz) if (cx % 1 or cz % 1) else math.hypot(x - cx, z - cz)
                if d <= r + 0.01 and (not ring or d > r - 1.0):
                    self.put(x, y, z, part)

    def column(self, x, y0, y1, z, part):
        for y in range(y0, y1 + 1):
            self.put(x, y, z, part)

    def clear(self, x0, y0, z0, x1, y1, z1):
        for x in range(x0, x1 + 1):
            for y in range(y0, y1 + 1):
                for z in range(z0, z1 + 1):
                    self.cells.pop((x, y, z), None)

    # --- facts -----------------------------------------------------------------------
    def bounds(self):
        xs, ys, zs = zip(*self.cells)
        return (min(xs), min(ys), min(zs)), (max(xs), max(ys), max(zs))

    def size_cells(self):
        lo, hi = self.bounds()
        return tuple(hi[a] - lo[a] + 1 for a in range(3))

    def coat(self):
        used = sorted(set(self.cells.values()))
        return {PARTS[p][0]: {"part": p, "srgb": f"#{PARTS[p][1]:06X}", "glows": PARTS[p][2]} for p in used}

    # --- the .cvm --------------------------------------------------------------------
    def downsampled(self):
        """The 0.25 m version: each 2x2x2 block is set when any of its cells is (so a stake
        one cell thick survives), in its most common part, a light winning a tie."""
        blocks = {}
        for (x, y, z), p in self.cells.items():
            blocks.setdefault((x // 2, y // 2, z // 2), []).append(p)
        out = Model(self.name, self.title, self.idea)
        for k, parts in blocks.items():
            c = Counter(parts)
            best = max(c.items(), key=lambda kv: (kv[1], PARTS[kv[0]][2]))[0]
            out.cells[k] = best
        return out

    def cvm(self, voxel_m):
        """One `.cvm` (CVM2, kind 1: an animal-kind file with one bin and one state, as the
        specimens are), its cells sorted. Light parts carry the accent tag (0x30), the rest
        trunk (0x00)."""
        used = sorted({PARTS[p][0] for p in self.cells.values()})
        index = {slot: i for i, slot in enumerate(used)}
        b = bytearray(b"CVM2")
        b += bytes([1, len(used)])
        for slot in used:
            nb = slot.encode()
            b += bytes([len(nb)]) + nb
        b += bytes([1, 4]) + b"full" + struct.pack("<d", 1.0)
        b += struct.pack("<H", 1)
        sx = self.size_cells()[0]
        b += struct.pack("<dd", sx * voxel_m, 0.0)
        b += bytes([1])
        cells = sorted(self.cells.items())
        b += struct.pack("<I", len(cells))
        for (x, y, z), p in cells:
            assert all(-128 <= v <= 127 for v in (x, y, z))
            slot, _, glows = PARTS[p]
            b += struct.pack("<bbbBB", x, y, z, index[slot], 0x30 if glows else 0x00)
        return bytes(b)


def write_library(models, root):
    """`root/125` and `root/250`: every model's `.cvm` and a manifest naming them as
    specimens (the loader's `ModelLibrary::load` reads them back), plus `root/coats.json`
    (each model's slot colours) and `root/models.tsv` (sizes and counts)."""
    import os
    for voxel_m, sub in ((0.125, "125"), (0.25, "250")):
        d = os.path.join(root, sub)
        os.makedirs(d, exist_ok=True)
        specimens = {}
        detail = {}
        for m in models:
            mm = m if voxel_m == 0.125 else m.downsampled()
            fname = f"{m.name}.cvm"
            data = mm.cvm(voxel_m)
            with open(os.path.join(d, fname), "wb") as f:
                f.write(data)
            specimens[m.name] = fname
            sx, sy, sz = mm.size_cells()
            detail[m.name] = {"bytes": len(data), "cells": len(mm.cells), "size_cells": [sx, sy, sz],
                              "size_m": [sx * voxel_m, sy * voxel_m, sz * voxel_m]}
        manifest = {"format": "CVM2", "voxel_m": voxel_m, "note": "BUILD-MODELS round 1 candidates (2026-11-26); "
                    "nothing here is picked. Frame: anchor = the air cell over the origin face, +y up, front -z.",
                    "specimens": specimens, "detail": detail}
        with open(os.path.join(d, "manifest.json"), "w") as f:
            json.dump(manifest, f, indent=1)
    coats = {m.name: {"title": m.title, "idea": m.idea, "coat": m.coat()} for m in models}
    with open(os.path.join(root, "coats.json"), "w") as f:
        json.dump(coats, f, indent=1)
    with open(os.path.join(root, "models.tsv"), "w") as f:
        f.write("name\ttitle\tsize_cells_xyz\tsize_m_xyz\tvoxels_125\tvoxels_250\n")
        for m in models:
            sx, sy, sz = m.size_cells()
            f.write(f"{m.name}\t{m.title}\t{sx}x{sy}x{sz}\t{sx*VOXEL_M:.3f}x{sy*VOXEL_M:.3f}x{sz*VOXEL_M:.3f}\t"
                    f"{len(m.cells)}\t{len(m.downsampled().cells)}\n")
