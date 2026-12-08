"""FINE-PLANTS-7: pack a fine plant bake into the game's model files (no Blender needed).

`bake_fine_models.py --plants` writes one FVX1 file a model into a run folder under `art/`
(`<species>/sNN-vV-kK.fvx`); the game loads nothing from `art/`, so this installs each species
as one tracked file, `assets/voxel-models/fine/<species>.fvp`:

    "FVP1", u32 count,
    count x (u8 name length, name ("s05-v0-k0"), u32 offset from the file's start,
             u32 packed length, u32 unpacked length),
    the models' frames.

Each frame is one zstd frame (level 19) of a model's FVX1 bytes with its cell array turned into
columns: the header unchanged (through the cell count), then x, y and z each as the i16 step
from the cell before (the first from 0, wrapping), then the material, tag and bone bytes. A model
unpacks alone (the game reads one frame per model), to its FVX1 file's exact bytes.

    python3 scripts/blender/fine_pack.py RUN_MODELS_DIR [DEST_DIR]
"""

import os
import struct
import sys
from compression import zstd

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
DEST = os.path.join(REPO, "assets", "voxel-models", "fine")
LEVEL = 19


def header_len(b):
    """Bytes of an FVX1 file before its cells (through the u32 count), and the count."""
    assert b[:4] == b"FVX1", "not an FVX1 file"
    at = 4 + 1 + 4 + 2
    nm = b[at]
    at += 1
    for _ in range(nm):
        at += 1 + b[at]
    nb = b[at]
    at += 1
    for _ in range(nb):
        at += 1 + b[at] + 1
    (n,) = struct.unpack_from("<I", b, at)
    at += 4
    assert len(b) == at + 9 * n, "FVX1 length does not match its cell count"
    return at, n


def columns(b):
    """An FVX1 file's bytes with its cells as delta columns (same length)."""
    at, n = header_len(b)
    out = bytearray(b[:at])
    for axis in range(3):
        prev = 0
        col = bytearray(2 * n)
        for i in range(n):
            (v,) = struct.unpack_from("<h", b, at + 9 * i + 2 * axis)
            struct.pack_into("<h", col, 2 * i, ((v - prev + 0x8000) & 0xFFFF) - 0x8000)
            prev = v
        out += col
    for k in range(3):
        out += bytes(b[at + 6 + k :: 9][:n])
    assert len(out) == len(b)
    return bytes(out)


def pack(species_dir, dest):
    names = sorted(f[:-4] for f in os.listdir(species_dir) if f.endswith(".fvx"))
    assert names, f"no .fvx models in {species_dir}"
    frames = []
    for name in names:
        with open(os.path.join(species_dir, name + ".fvx"), "rb") as fh:
            raw = fh.read()
        col = columns(raw)
        frames.append((name, zstd.compress(col, level=LEVEL), len(col)))
    index = sum(1 + len(n.encode()) + 12 for n, _, _ in frames)
    at = 8 + index
    head = bytearray(b"FVP1") + struct.pack("<I", len(frames))
    for name, frame, raw_len in frames:
        enc = name.encode()
        head += struct.pack("<B", len(enc)) + enc + struct.pack("<III", at, len(frame), raw_len)
        at += len(frame)
    tmp = dest + ".part"
    with open(tmp, "wb") as fh:
        fh.write(head)
        for _, frame, _ in frames:
            fh.write(frame)
    os.replace(tmp, dest)
    return len(frames), at


def install(run_dir, dest_dir=DEST):
    """Pack every species folder of a bake run into `dest_dir/<species>.fvp`."""
    os.makedirs(dest_dir, exist_ok=True)
    for sp in sorted(os.listdir(run_dir)):
        d = os.path.join(run_dir, sp)
        if not os.path.isdir(d) or not any(f.endswith(".fvx") for f in os.listdir(d)):
            continue
        n, size = pack(d, os.path.join(dest_dir, sp + ".fvp"))
        print(f"installed {sp}: {n} models, {size} bytes", flush=True)


if __name__ == "__main__":
    assert len(sys.argv) in (2, 3), __doc__
    install(sys.argv[1], *(sys.argv[2:3] or [DEST]))
