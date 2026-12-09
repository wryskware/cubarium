"""A garment piece as an FVX1 file (crates/cubarium/src/voxel/fine.rs `parse_fvx`) and its palette.json.

FVX1: b"FVX1", u8 kind (1: rigged), f32 voxel_m, u16 per_world, u8 n materials x (u8 len, name), u8 n bones x
(u8 len, name, u8 parent or 255), u32 n cells, n x (i16 x, i16 y, i16 z, u8 material, u8 tag, u8 bone).
A cell's x, y, z is its fine cell in the skeleton's frame (x forward, y up, z the wearer's left; the cell spans
[x, x + 1)), on the body named in garments.json. Tags (model.rs `Tag::to_byte` bytes): SHELL (0x00) a shell cell,
its bone the one its skin voxel belongs to; FREE | part (0x20 + part, a drape) a free part's cell, rigid on its bone.
"""
import json
import struct

import numpy as np

VOXEL_M = 1 / 256
PER_WORLD = 32
SHELL = 0x00
FREE = 0x20


def write(path, cells, materials, names, parents):
    """`cells`: structured array with x, y, z, m (index into `materials`), t, b (index into `names`)."""
    b = bytearray(b'FVX1')
    b += struct.pack('<BfH', 1, VOXEL_M, PER_WORLD)
    b += struct.pack('<B', len(materials))
    for m in materials:
        e = m.encode()
        b += struct.pack('<B', len(e)) + e
    b += struct.pack('<B', len(names))
    for n, p in zip(names, parents):
        e = n.encode()
        b += struct.pack('<B', len(e)) + e + struct.pack('<B', 255 if p < 0 else p)
    b += struct.pack('<I', len(cells))
    rec = np.zeros(len(cells), dtype=[('x', '<i2'), ('y', '<i2'), ('z', '<i2'), ('m', 'u1'), ('t', 'u1'), ('b', 'u1')])
    for k in ('x', 'y', 'z', 'm', 't', 'b'):
        rec[k] = cells[k]
    b += rec.tobytes()
    with open(path, 'wb') as f:
        f.write(b)
    return len(b)


def read(path):
    b = open(path, 'rb').read()
    assert b[:4] == b'FVX1'
    at = 4
    kind, vox, per = struct.unpack_from('<BfH', b, at); at += 7
    def name():
        nonlocal at
        n = b[at]; s = b[at + 1:at + 1 + n].decode(); at += 1 + n
        return s
    nm = b[at]; at += 1
    materials = [name() for _ in range(nm)]
    nb = b[at]; at += 1
    names, parents = [], []
    for _ in range(nb):
        names.append(name()); parents.append(b[at]); at += 1
    n, = struct.unpack_from('<I', b, at); at += 4
    assert len(b) - at == 9 * n
    rec = np.frombuffer(b, dtype=[('x', '<i2'), ('y', '<i2'), ('z', '<i2'), ('m', 'u1'), ('t', 'u1'), ('b', 'u1')],
                        count=n, offset=at)
    return dict(kind=kind, voxel_m=vox, per_world=per, materials=materials, names=names, parents=parents, cells=rec)


def write_palette(path, palette):
    json.dump({n: {'srgb': '#' + c.upper(), 'glows': False} for n, c in palette.items()}, open(path, 'w'), indent=1)
