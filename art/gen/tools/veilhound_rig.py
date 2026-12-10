#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy", "scipy", "pillow", "moderngl"]
# ///
"""Build, inspect and exchange Veilhound rigs. See VEILHOUND-RIG.md."""
from __future__ import annotations

import argparse
import json
import os
import struct
import subprocess
import tempfile
from pathlib import Path
from types import SimpleNamespace

import numpy as np
from PIL import Image, ImageDraw, ImageFont
from scipy import ndimage, sparse

import org_rig


# Mane steps, youngest first. Every age past young carries mane voxels (fur) found against young.
AGES = ("young", "mane-033", "mane-066", "old")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def model_surface(path, owner, lo, pitch):
    """Read voxkit's coloured rectangle soup. Prove that it covers each exposed face once."""
    glb = GlbData.read(path)
    doc = glb.doc

    def vec3(index):
        a = doc["accessors"][index]
        require(a["type"] == "VEC3" and a["componentType"] == 5126, "Expected voxkit float3 accessor")
        return glb.get(index).reshape(-1, 4, 3)

    # One albedo and material per voxel, with six independent face-coverage bits.
    filled = owner != 255
    bits = np.zeros_like(owner)
    colour = np.zeros(owner.shape, np.int64)
    for prim in doc["meshes"][0]["primitives"]:
        a = prim["attributes"]
        p = vec3(a["POSITION"]) * [1, 1, -1] / pitch
        require(np.allclose(p, np.rint(p), rtol=0, atol=1e-4), "Off-lattice source rectangle")
        p = np.rint(p).astype(int) - lo
        normal = vec3(a["NORMAL"])[:, 0, :] * [1, 1, -1]
        linear = vec3(a["COLOR_0"])[:, 0, :]
        rgb = np.rint(255 * np.where(linear <= 0.0031308, linear * 12.92,
                                     1.055 * linear ** (1 / 2.4) - 0.055)).astype(int)
        codes = rgb @ [65536, 256, 1] + (prim.get("material", 0) << 24)
        for axis in range(3):
            u, v = (axis + 1) % 3, (axis + 2) % 3
            for sign in (-1, 1):
                sel = normal[:, axis] == sign
                if not np.any(sel):
                    continue
                base = p[sel].min(1)
                extent = p[sel].max(1) - base
                area = extent[:, u] * extent[:, v]
                require(np.all(area > 0) and not extent[:, axis].any(), "Invalid rectangle")
                base[:, axis] -= sign > 0
                i = np.repeat(np.arange(len(base)), area)
                offset = np.arange(len(i)) - np.repeat(area.cumsum() - area, area)
                cells = base[i]
                cells[:, u] += offset // extent[i, v]
                cells[:, v] += offset % extent[i, v]
                at = tuple(cells.T)
                bit = 1 << (2 * axis + int(sign > 0))
                require(np.all((cells >= 0) & (cells < owner.shape)) and filled[at].all(),
                        "Rectangle outside occupied volume")
                old = bits[at]
                require(not (old & bit).any() and np.all((old == 0) | (colour[at] == codes[sel][i])),
                        "Conflicting source surfaces")
                require(len(np.unique(np.ravel_multi_index(at, owner.shape))) == len(i),
                        "Overlapping source rectangles")
                colour[at] = codes[sel][i]
                bits[at] |= bit

    for axis in range(3):
        for sign in (-1, 1):
            neighbour = np.roll(filled, -sign, axis=axis)
            edge = [slice(None)] * 3
            edge[axis] = -1 if sign > 0 else 0
            neighbour[tuple(edge)] = False
            bit = 1 << (2 * axis + int(sign > 0))
            require(np.array_equal((bits & bit) != 0, filled & ~neighbour),
                    "GLB does not match exposed voxel faces of side file")
    return colour, doc["materials"]


def cell_influences(owner, names, pitch, fur):
    """Truncated face-connected geodesic kernels, calculated in each owner's local box."""
    filled = owner != 255
    ids = np.full(owner.shape, -1, np.int32)
    ids[filled] = np.arange(filled.sum())
    rows, cols, values = [], [], []
    for b, name in enumerate(names):
        points = np.argwhere(owner == b)
        if not len(points):
            continue
        # Fine lip quadrants need a shorter reach than the folding trunk or thick limbs.
        radius_m = 0.16 if name.split(".")[0] in {"root", "spine", "chest", "neck", "head"} else 0.12
        if name.startswith("lip."):
            radius_m = 0.035
        radius = max(2, int(round(radius_m / pitch)))
        low = np.maximum(0, points.min(0) - radius)
        high = np.minimum(owner.shape, points.max(0) + radius + 1)
        box = tuple(slice(a, z) for a, z in zip(low, high))
        local = owner[box]
        reached = local == b
        frontier = reached.copy()
        for d in range(radius):
            found = ids[box][frontier]
            rows.append(found)
            cols.append(np.full(len(found), b, np.int32))
            values.append(np.full(len(found), (0.5 + 0.5 * np.cos(np.pi * d / radius)) ** 2, np.float32))
            frontier = ndimage.binary_dilation(frontier, mask=filled[box]) & ~reached
            reached |= frontier
    w = sparse.coo_matrix((np.concatenate(values), (np.concatenate(rows), np.concatenate(cols))),
                          shape=(int(filled.sum()), len(names))).tocsr()
    # Fade each influence as it leaves the top four. Simple truncation can swap an
    # entire limb influence between adjacent voxels where five weights nearly tie.
    blocks = []
    for start in range(0, w.shape[0], 8192):
        dense = w[start:start + 8192].toarray()
        order = np.argsort(-dense, axis=1, kind="stable")[:, :4]
        best = np.take_along_axis(dense, order, axis=1)
        rows = np.repeat(np.arange(len(dense)), 4)
        blocks.append(sparse.csr_matrix((best.ravel(), (rows, order.ravel())), shape=dense.shape))
    field = sparse.vstack(blocks, format="csc")
    field.eliminate_zeros()
    cells = np.argwhere(filled)
    for b in range(len(names)):
        span = slice(field.indptr[b], field.indptr[b + 1])
        pts = cells[field.indices[span]]
        if not len(pts):
            continue
        low = np.maximum(0, pts.min(0) - 1)
        high = np.minimum(owner.shape, pts.max(0) + 2)
        box = tuple(slice(a, z) for a, z in zip(low, high))
        solid = filled[box]
        at = tuple((pts - low).T)
        reached = solid.copy()
        reached[at] = False
        width = max(3, round((0.02 if names[b].startswith("lip.") else 0.06) / pitch))
        fade = np.ones(solid.shape, np.float32)
        for distance in range(1, width):
            near = ndimage.binary_dilation(reached, mask=solid)
            fade[near & ~reached] = (distance / width) ** 1.6
            reached = near
        field.data[span] *= fade[at]
    field = sparse.diags(1 / np.asarray(field.sum(1)).ravel()) @ field.tocsr()
    if fur.any():
        # At the old-only fringe root share the surrounding skin. Beyond the
        # attachment, each lock rides the model's labelled growth bone alone.
        growing = filled & ~fur
        depth = np.ones(owner.shape, np.float32)
        width = max(2, round(.07 / pitch))
        for d in range(width):
            next_layer = ndimage.binary_dilation(growing, mask=filled)
            depth[next_layer & ~growing] = (d + 1) / width
            growing = next_layer
        # Neighbouring locks with different attachments can touch. Keep their
        # joint blend at that contact instead of pulling coincident tips apart.
        own = np.asarray(field[np.arange(field.shape[0]), owner[filled]]).ravel()
        confidence = np.clip((own - .65) / .35, 0, 1)
        rigid = (depth * fur)[filled] * confidence**2
        attached = sparse.csr_matrix((rigid, (np.arange(len(rigid)), owner[filled])), shape=field.shape)
        field = sparse.diags(1 - rigid) @ field + attached
    return ids, field


def standing_model(folder, age):
    stem = folder / f"veilhound-{age}-standing"
    with np.load(stem.with_suffix(".bones.npz")) as data:
        names, parents = data["names"].tolist(), data["parents"]
        owner, lo, pitch = data["bone"], data["lo"], float(data["voxel_m"])
    require(0 < len(names) <= 64 and max(owner.shape) <= 512, "Source exceeds fine-pass limits")
    require(np.all((parents >= -1) & (parents < np.arange(len(names)))), "Invalid parent order")
    require(np.all((owner == 255) | (owner < len(names))), "Unknown voxel owner")
    colour, materials = model_surface(stem.with_suffix(".glb"), owner, lo, pitch)
    filled = owner != 255
    fur = np.zeros_like(filled)
    if age != "young":
        with np.load(folder / "veilhound-young-standing.bones.npz") as young:
            require(young["names"].tolist() == names and np.array_equal(young["parents"], parents)
                    and float(young["voxel_m"]) == pitch, "Incompatible age variants")
            q = np.argwhere(filled)
            coords = q + lo - young["lo"]
            base = young["bone"]
            inside = ((coords >= 0) & (coords < base.shape)).all(1)
            fur[tuple(q.T)] = True
            fur[tuple(q[inside].T)] = base[tuple(coords[inside].T)] == 255
    ids, weights = cell_influences(owner, names, pitch, fur)
    body = SimpleNamespace(solid=filled, shell=filled, off=-lo, colour=colour)
    mesh = org_rig.mesh_of(body, ids, weights, 0)
    codes = mesh["c"]
    mesh["p"] = (mesh["p"] * pitch).astype(np.float32)
    mesh["n"] = mesh["n"].astype(np.float32)
    mesh["material"] = (codes[mesh["t"][:, 0]] >> 24).astype(int)
    mesh["materials"] = materials
    mesh["c"] = np.column_stack((codes >> 16, codes >> 8, codes, np.full(len(codes), 255))).astype(np.uint8)
    seam = articulate_mouth(mesh, names, owner, lo, pitch)
    mesh["mouth"] = line_mouth(mesh, seam, folder, names, pitch)
    return names, parents, mesh, pitch, owner, lo, ids, weights


def write_rig(folder, names, parents, joints, mesh, clips, pitch, stem="veilhound"):
    """The optional 1/64-voxel face inset resolves nearest-triangle half-voxel ties. `stem` names the files
    (BODY-DRAW: the colonist bodies are written by this too)."""
    require(0 < len(names) <= 64 and len(parents) == len(names) and
            all(-1 <= parent < i for i, parent in enumerate(parents)), "Invalid skeleton")
    require(np.isfinite(mesh["p"]).all() and np.isfinite(mesh["n"]).all(), "Invalid geometry")
    require(np.all(mesh["w"].sum(1) == 255) and np.all((mesh["w"] == 0) | (mesh["j"] < len(names))),
            "Invalid skin weights")
    require(np.min(mesh["t"]) >= 0 and np.max(mesh["t"]) < len(mesh["p"]), "Invalid triangle indices")
    for name, c in clips.items():
        m = c["matrices"]
        require(m.shape[1:] == (len(names), 4, 4) and len(m) and np.isfinite(m).all(),
                f"Invalid pose samples for {name}")
        speed = c.get("speed_mps")
        require(speed is None or (np.isfinite(speed) and speed >= 0), f"Invalid speed for {name}")
    per = round(0.125 / pitch)
    require(per > 0 and per & (per - 1) == 0 and np.isclose(per * pitch, 0.125),
            "Fine pitch must divide a 125-mm world voxel by a power of two")
    p = mesh["p"]
    box = np.ceil(np.ptp(p, axis=0) / pitch - 1e-5).astype(int)
    require(len(names) <= 64 and max(box) <= 512, f"Fine-pass limits exceeded: {len(names)} bones, {box}")
    folder.mkdir(parents=True, exist_ok=True)
    v = np.zeros(len(p), org_rig.VERTEX)
    v["p"] = p - mesh["n"] * (pitch * org_rig.EPS)
    v["c"], v["j"], v["w"] = mesh["c"], mesh["j"], mesh["w"]
    face_file = f"{stem}-surface.bin"
    triangles = mesh["t"].astype("<u4")
    with (folder / face_file).open("wb") as f:
        v.tofile(f)
        triangles.tofile(f)
    doc = dict(format="FRIG1", units="m", length_m=float(np.ptp(p[:, 0])), vertex_stride=v.itemsize,
               voxel_m=pitch, per_world=per, levels=per.bit_length(), box_voxels=box.tolist(),
               bones=[dict(name=n, parent=int(i), head=h.tolist()) for n, i, h in zip(names, parents, joints)],
               meshes=[dict(name=f"{stem}-surface", vertices=len(p), triangles=len(triangles), file=face_file)],
               clips=[])
    for index, (name, clip) in enumerate(clips.items()):
        m = clip["matrices"]
        file = f"{stem}-motion-{index}.bin"
        np.ascontiguousarray(m.transpose(0, 1, 3, 2), dtype="<f4").tofile(folder / file)
        metadata = dict(name=name, frames=len(m), fps=clip["fps"], loop=clip["loop"], file=file)
        if clip.get("speed_mps") is not None:
            metadata["speed_mps"] = float(clip["speed_mps"])
        doc["clips"].append(metadata)
    (folder / "rig.json").write_text(json.dumps(doc, indent=2, allow_nan=False) + "\n")
    return doc


def read_rig(folder):
    """Independent little-endian reader following frig::read; validate fine-pass limits too."""
    doc = json.loads((folder / "rig.json").read_text())
    require(doc["format"] == "FRIG1" and doc["units"] == "m" and doc["length_m"] > 0, "Invalid FRIG1")
    bones = doc["bones"]
    require(0 < len(bones) <= 64 and all(-1 <= b["parent"] < i for i, b in enumerate(bones)), "Invalid bones")
    stride = doc.get("vertex_stride", 32)
    require(stride >= 24, "Invalid FRIG1 stride")
    models, motions = [], {}
    for spec in doc["meshes"]:
        data = (folder / spec["file"]).read_bytes()
        nv, nt = spec["vertices"], spec["triangles"]
        require(len(data) == stride * nv + 12 * nt and nv > 0 and nt > 0, "Invalid mesh size")
        layout = np.dtype(dict(names=["p", "c", "j", "w"], formats=[("<f4", 3), ("u1", 4),
                               ("u1", 4), ("u1", 4)], offsets=[0, 12, 16, 20], itemsize=stride))
        v = np.frombuffer(data, layout, nv)
        t = np.frombuffer(data, "<u4", 3 * nt, offset=nv * stride).reshape(-1, 3)
        require(np.isfinite(v["p"]).all() and np.max(t) < nv, "Invalid vertex or triangle")
        require(np.all((v["j"] < len(bones)) | (v["w"] == 0)) and np.all(v["w"].sum(1) == 255),
                "Invalid joint indices or weights")
        models.append((v, t))
    for spec in doc["clips"]:
        m = np.fromfile(folder / spec["file"], "<f4").reshape(spec["frames"], len(bones), 4, 4).swapaxes(2, 3)
        require(len(m) > 0 and np.isfinite(m).all() and np.isfinite(spec["fps"]) and spec["fps"] > 0 and
                np.isfinite(spec.get("speed_mps", 0)) and spec.get("speed_mps", 0) >= 0, "Invalid clip")
        motions[spec["name"]] = m
    require(models, "Missing mesh")
    return doc, models, motions


def skin_map(p, j, w, bones):
    """Sparse linear map from stacked affine transforms to skinned positions."""
    homogeneous = np.column_stack((p, np.ones(len(p), np.float32)))
    data = (w[..., None] / np.float32(255) * homogeneous[:, None, :]).astype(np.float32)
    cols = j.astype(np.int32)[..., None] * 4 + np.arange(4, dtype=np.int32)
    op = sparse.csr_matrix((data.ravel(), cols.ravel(), np.arange(0, 16 * (len(p) + 1), 16)),
                           shape=(len(p), 4 * bones))
    op.eliminate_zeros()
    return op


def baked_weights(mesh, owner, lo, pitch, bone_count):
    """Reference fine_skin::voxelise for the generated axis-aligned unit quads.

    The nearest point from the occupied centre is the face's diagonal midpoint.
    Equal-distance faces keep the first triangle. The six-neighbour interior flood
    inherits the first source in X-fastest order, as in the engine's FIFO.
    """
    p, tris = mesh["p"], mesh["t"]
    q = np.rint(p[tris] / pitch).astype(np.int32)
    nonzero = np.any(np.cross(q[:, 1] - q[:, 0], q[:, 2] - q[:, 0]), axis=1)
    tris, q = tris[nonzero], q[nonzero]
    # The generated triangles are [0,1,2] or [0,2,3]. Find the shared diagonal.
    lengths = np.sum((q - np.roll(q, -1, axis=1)) ** 2, axis=2)
    edge = lengths.argmax(1)
    a, b = tris[np.arange(len(tris)), edge], tris[np.arange(len(tris)), (edge + 1) % 3]
    xyz = (p[a] + p[b]) / (2 * pitch) - .5 * mesh["n"][a]
    cell = np.floor(xyz).astype(int) - lo
    flat = np.ravel_multi_index(cell.T, owner.shape, order="F")
    surf_id, first = np.unique(flat, return_index=True)
    a, b = a[first], b[first]
    dense = np.zeros((len(a), bone_count), np.float32)
    r = np.arange(len(a))
    for v in (a, b):
        for j in range(4):
            np.add.at(dense, (r, mesh["j"][v, j]), mesh["w"][v, j])
    # fine_skin::heaviest4 resolves ties in favour of the lower bone index.
    js = np.argsort(-dense, axis=1, kind="stable")[:, :4]
    raw = np.take_along_axis(dense, js, axis=1)
    raw = raw / raw.sum(1, keepdims=True) * 255
    ws = np.floor(raw).astype(np.int32)
    remainder = 255 - ws.sum(1)
    rank = np.argsort(-(raw - ws), axis=1, kind="stable")
    for k in range(4):
        ws[r, rank[:, k]] += remainder > k
    missing = len(surf_id)
    origin = np.full(owner.shape, missing, np.int32)
    origin[np.unravel_index(surf_id, owner.shape, order="F")] = np.arange(missing)
    skin = origin != missing
    body = ndimage.binary_fill_holes(np.pad(skin, 1))[1:-1, 1:-1, 1:-1]
    require(np.array_equal(skin, (owner != 255) & ~ndimage.binary_erosion(owner != 255)),
            "Reconstructed triangle surface differs from voxel side file")
    while True:
        todo = body & (origin == missing)
        if not todo.any():
            break
        adjacent = ndimage.minimum_filter(origin, footprint=ndimage.generate_binary_structure(3, 1),
                                          mode="constant", cval=missing)
        origin[todo] = adjacent[todo]
    return js[origin[owner != 255]], ws[origin[owner != 255]], skin


def joint_neighbours(owner, ids, weights, lo, pitch, names, mesh):
    """All face-neighbour pairs whose assigned bones differ, grouped by bone pair."""
    pairs, groups, exposed = [], [], []
    baked_j, baked_w, skin = baked_weights(mesh, owner, lo, pitch, len(names))
    for axis in range(3):
        a, b = [slice(None)] * 3, [slice(None)] * 3
        a[axis], b[axis] = slice(None, -1), slice(1, None)
        oa, ob = owner[tuple(a)], owner[tuple(b)]
        keep = (oa != ob) & (oa != 255) & (ob != 255)
        pairs.append(np.c_[ids[tuple(a)][keep], ids[tuple(b)][keep]])
        exposed.append(skin[tuple(a)][keep] & skin[tuple(b)][keep])
        u, v = oa[keep].astype(int), ob[keep].astype(int)
        groups.append(np.minimum(u, v) * len(names) + np.maximum(u, v))
    pairs = np.concatenate(pairs)
    groups = np.concatenate(groups)
    order = np.argsort(groups)
    groups, starts = np.unique(groups[order], return_index=True)
    active, links = np.unique(pairs[order].ravel(), return_inverse=True)
    left, right = links.reshape(-1, 2).T
    j, w = org_rig.top4(weights[active].toarray())
    p = (np.argwhere(owner != 255)[active] + lo + 0.5) * pitch
    op = skin_map(p, j, w, len(names))
    baked = skin_map(p, baked_j[active], baked_w[active], len(names))
    return (op[left] - op[right]), (baked[left] - baked[right]), np.concatenate(exposed)[order], starts, [names[i // len(names)] + "/" + names[i % len(names)] for i in groups]


def contact_error(path, mask, speed, fps, loop):
    """Maximum displacement of a skinned sole marker from its touchdown, including the loop seam."""
    if not np.any(mask):
        return None
    if loop and not np.all(mask):
        # Put the cycle boundary in flight, then add travel in unwrapped time.
        offset = np.flatnonzero(~mask)[0]
        path, mask = np.roll(path, -offset, axis=0), np.roll(mask, -offset)
    path = path.copy()
    path[:, 0] += speed * np.arange(len(path)) / fps
    frames = np.flatnonzero(mask)
    return max(float(np.linalg.norm(path[s] - path[s[0]], axis=1).max())
               for s in np.split(frames, np.flatnonzero(np.diff(frames) != 1) + 1))


def check_clips(names, parents, bind, clips, mesh, pitch, owner, lo, ids, weights):
    """Ground both exported surfaces and measure every frame with the quantised weights."""
    p, j, w = mesh["p"], mesh["j"], mesh["w"]
    # Ordinary lattice corners share weights. A closed lip seam has two moving banks.
    _, unique = np.unique(np.column_stack((p, j, w)), axis=0, return_index=True)
    nb = len(names)
    exact = skin_map(p[unique], j[unique], w[unique], nb)
    inset = skin_map(p - org_rig.EPS * pitch * mesh["n"], j, w, nb)
    seams, baked, exposed, offsets, groups = joint_neighbours(owner, ids, weights, lo, pitch, names, mesh)
    soles = {}
    for paw in set().union(*(c["contacts"] for c in clips.values())):
        vertices = np.flatnonzero(j[:, 0] == paw)
        require(len(vertices) > 0, f"Missing foot skin for {names[paw]}")
        bottom = vertices[p[vertices, 1] <= p[vertices, 1].min() + 0.001 * pitch]
        # Actual corner nearest the sole centre, never a hovering skeleton joint.
        point = bottom[np.argmin(np.linalg.norm(p[bottom] - np.mean(p[bottom], axis=0), axis=1))]
        soles[paw] = skin_map(p[[point]], j[[point]], w[[point]], nb)
    children = np.flatnonzero(parents >= 0)
    length = np.linalg.norm(bind[children] - bind[parents[children]], axis=1)
    checks = {}
    for name, clip in clips.items():
        mats = clip["matrices"]
        y = mats[:, :, 1, :].reshape(len(mats), -1).T
        low = np.full(len(mats), np.inf)
        for start in range(0, len(mats), 24):
            batch = slice(start, start + 24)
            low[batch] = np.minimum((exact @ y[:, batch]).min(0), (inset @ y[:, batch]).min(0))
        shift = -low + 2e-7
        if name not in ("asleep", "lie-down", "get-up"):
            shift = np.maximum(shift, 0)
        mats[:, :, 1, 3] += shift[:, None]
        xyz = mats[:, :, :3, :].transpose(1, 3, 0, 2).reshape(nb * 4, -1)
        spread = np.zeros(len(groups))
        solid_spread = np.zeros(len(groups))
        surface_max = 0.0
        for start in range(0, len(mats), 12):
            d = (seams @ xyz[:, 3 * start:3 * (start + 12)]).reshape(seams.shape[0], -1, 3)
            sq = np.einsum("ijk,ijk->ij", d, d).max(1)
            spread = np.maximum(spread, np.maximum.reduceat(sq, offsets))
            d = (baked @ xyz[:, 3 * start:3 * (start + 12)]).reshape(baked.shape[0], -1, 3)
            sq = np.einsum("ijk,ijk->ij", d, d).max(1)
            solid_spread = np.maximum(solid_spread, np.maximum.reduceat(sq, offsets))
            surface_max = max(surface_max, float(sq[exposed].max()))
        pos = (mats[..., :3, :3] @ bind[..., None])[..., 0] + mats[..., :3, 3]
        lengths = np.linalg.norm(pos[:, children] - pos[:, parents[children]], axis=2)
        contacts, heights = {}, {}
        for b, mask in clip["contacts"].items():
            if mask.any():
                track = (soles[b] @ xyz).reshape(-1, 3)
                contacts[names[b]] = contact_error(track, mask, clip.get("speed_mps") or 0, clip["fps"], clip["loop"])
                heights[names[b]] = float(abs(track[mask, 1]).max())
        # Verify from the final float32 matrices, including rounding after lifting.
        ground_y = mats[:, :, 1, :].reshape(len(mats), -1).T
        minimum = min(min(float((op @ ground_y[:, a:a+24]).min()) for a in range(0, len(mats), 24))
                      for op in (exact, inset))
        require(minimum >= -1e-7, f"{name} goes below ground")
        flank_drift = None
        if name == "asleep":
            lowest = int((exact @ ground_y[:, :1]).argmin())
            track = (exact[lowest] @ xyz).reshape(-1, 3)
            flank_drift = float(np.linalg.norm(track - track[:1], axis=1).max())
        error = np.maximum(0, np.sqrt(spread) - pitch)
        checks[name] = dict(frames=len(mats), fps=clip["fps"], loop=clip["loop"],
                            duration_s=len(mats) / clip["fps"], speed_mps=clip.get("speed_mps"),
                            max_bone_length_error_m=float(np.max(np.abs(lengths - length))),
                            max_sole_drift_m=max(contacts.values(), default=None),
                            max_sole_height_m=max(heights.values(), default=None),
                            per_sole_drift_m=contacts, per_sole_height_m=heights,
                            min_skin_y_m=minimum, flank_support_drift_m=flank_drift, max_floor_shift_m=float(np.max(abs(shift))),
                            max_neighbour_extension_m=float(error.max()), neighbour_pairs=seams.shape[0],
                            baked_exterior_neighbour_extension_m=max(0, surface_max ** 0.5 - pitch),
                            baked_solid_neighbour_extension_m=float(np.sqrt(solid_spread.max()) - pitch),
                            baked_per_joint_neighbour_extension_m=dict(zip(groups, (np.sqrt(solid_spread) - pitch).tolist())),
                            per_joint_neighbour_extension_m=dict(zip(groups, error.tolist())))
    return checks


def build_age(folder, out, age):
    names, parents, mesh, pitch, owner, lo, ids, weights = standing_model(folder, age)
    bind, clips = make_motion(folder, age)
    checks = check_clips(names, parents, bind, clips, mesh, pitch, owner, lo, ids, weights)
    rig = out / age / "rig"
    write_rig(rig, names, parents, bind, mesh, clips, pitch)
    doc, _, _ = read_rig(rig)
    glb = out / f"veilhound-{age}-rigged.glb"
    write_rigged_glb(glb, names, parents, bind, mesh, clips, pitch)
    spec = doc["meshes"][0]
    line = (f"FRIG1 {age} bones={len(names)} parents=ordered vertices={spec['vertices']} "
            f"triangles={spec['triangles']} weights=255 matrices=finite clips={len(clips)}")
    print(line, flush=True)
    # The Rust six-connected flood fills enclosed voids in a sealed voxel mesh.
    filled = owner != 255
    boundary = filled & ~ndimage.binary_erosion(filled)
    baked = ndimage.binary_fill_holes(np.pad(boundary, 1))[1:-1, 1:-1, 1:-1]
    return dict(predicted_enclosed_fill_voxels=int((baked & ~filled).sum()), mouth=mesh["mouth"],
                bones=doc["bones"], mesh=spec, occupied_voxels=int((owner != 255).sum()),
                box_voxels=doc["box_voxels"], voxel_m=pitch, per_world=doc["per_world"],
                levels=doc["levels"], checks=checks, reread=line)


# Motions use the source frame (+X forward, +Y up). Bone skin matrices act on
# column vectors in the already-posed standing mesh, including its far-leg stagger.
def _smooth(u):
    u = np.clip(u, 0.0, 1.0)
    return u * u * (3.0 - 2.0 * u)


def _cue(time, knots, values):
    """Cubic easing with stationary holds at each authored event."""
    k = np.clip(np.searchsorted(knots, time, side="right") - 1, 0, len(knots) - 2)
    knots, values = np.asarray(knots), np.asarray(values)
    return values[k] + (values[k + 1] - values[k]) * _smooth((time - knots[k]) / (knots[k + 1] - knots[k]))


def _transform_points(m, points):
    return (m[..., :3, :3] @ points[..., None])[..., 0] + m[..., :3, 3]


def _leg_ik(m, bind, ids, target, paw_rotation, toe_local, follow_knee=False):
    """Keep all three sagittal links rigid. Choose the feasible tarsus heading
    closest to its authored heading, then solve the elbow triangle analytically."""
    upper, lower, foot, paw = ids[:4]
    xy = bind[ids[:4], :2]
    delta = np.diff(xy, axis=0)
    lengths = np.linalg.norm(delta, axis=1)
    rest_angle = np.arctan2(delta[:, 1], delta[:, 0])
    baseline = _transform_points(m[:, ids[:4]], bind[ids[:4]])
    pivot = baseline[:, 0]
    goal = target[:, :2] - pivot[:, :2]
    length = np.maximum(np.linalg.norm(goal, axis=1), 1e-10)
    direction = np.arctan2(goal[:, 1], goal[:, 0])
    hint = baseline[:, 3, :2] - baseline[:, 2, :2]
    hint_angle = np.arctan2(hint[:, 1], hint[:, 0])
    # The wrist must lie inside the upper/lower two-link reach.
    reach = lengths[0] + lengths[1]
    cone = np.arccos(np.clip((length**2 + lengths[2]**2 - reach**2) / (2 * length * lengths[2]), -1, 1))
    diff = (hint_angle - direction + np.pi) % (2 * np.pi) - np.pi
    elbow_sign = np.sign(np.sin(rest_angle[0] - rest_angle[1]))
    if follow_knee:
        # Some poses carry the knee through straight to the other side.
        # Limit flexion near the crossing so changing branch is continuous.
        segments = np.diff(baseline[:, :3, :2], axis=1)
        headings = np.arctan2(segments[..., 1], segments[..., 0])
        knee = headings[:, 0] - headings[:, 1]
        elbow_sign = np.sign(np.sin(knee))
        max_flex = np.minimum(np.pi, 2 * np.arccos(np.clip(np.cos(knee), -1, 1)))
        min_reach_sq = lengths[0]**2 + lengths[1]**2 + 2 * lengths[0] * lengths[1] * np.cos(max_flex)
        inner = np.arccos(np.clip((length**2 + lengths[2]**2 - min_reach_sq) / (2 * length * lengths[2]), -1, 1))
        diff = np.copysign(np.maximum(np.abs(diff), inner), diff)
    ankle_angle = direction + np.clip(diff, -cone, cone)

    def unit(theta):
        return np.stack([np.cos(theta), np.sin(theta)], axis=-1)

    wrist = goal - lengths[2] * unit(ankle_angle)
    d = np.maximum(np.linalg.norm(wrist, axis=-1), 1e-10)
    alpha = np.arccos(np.clip((lengths[0]**2 + d**2 - lengths[1]**2) / (2 * lengths[0] * d), -1, 1))
    # Use the authored knee branch; alternating branches at nearly straight
    # legs would make the joint pop between adjacent frames.
    humerus = np.arctan2(wrist[:, 1], wrist[:, 0]) + elbow_sign * alpha
    ulna = wrist - lengths[0] * unit(humerus)
    forearm = np.arctan2(ulna[:, 1], ulna[:, 0])
    for i, (bone, heading) in enumerate(zip(ids[:3], (humerus, forearm, ankle_angle))):
        turn = heading - rest_angle[i]
        c, s = np.cos(turn), np.sin(turn)
        r = m[:, bone, :3, :3]
        r[:] = np.eye(3)
        r[:, 0, 0], r[:, 1, 1], r[:, 0, 1], r[:, 1, 0] = c, c, -s, s
        m[:, bone, :3, 3] = pivot - (r @ bind[bone, :, None])[..., 0]
        pivot = _transform_points(m[:, bone], bind[ids[i + 1]])
    m[:, paw, :3, :3] = paw_rotation
    m[:, paw, :3, 3] = pivot - (paw_rotation @ bind[paw, :, None])[..., 0]
    if len(ids) == 5:
        m[:, ids[4]] = m[:, paw] @ toe_local


def articulate_mouth(mesh, names, owner, lo, pitch):
    """Split the source's transverse painted muzzle seam. Every original face,
    colour and resting position is preserved. The two seam endpoints stay welded."""
    p, t, n = mesh['p'], mesh['t'], mesh['n']
    xyz = np.rint(p / pitch).astype(int)
    centre = xyz[t].mean(axis=1)
    face = np.floor(centre - .1 * n[t[:, 0]]).astype(int) - lo
    lips = [names.index('lip.' + name) for name in ('up', 'down', 'L', 'R')]
    front = (n[t[:, 0], 0] == 1) & np.isin(owner[tuple(face.T)], lips)
    colour = mesh['c'][t[front, 0], :3]
    palette = np.unique(colour, axis=0)
    if len(palette) < 2:
        return None
    dark = palette[np.argmin(palette @ [0.2126, .7152, .0722])]
    marked = np.flatnonzero(front)[np.all(colour == dark, axis=1)]
    seam = face[marked] + lo
    # Take the median horizontal course of the painted slit. The opposing
    # triangles stay welded where the seam's signed vertical influences vanish.
    y = int(np.median(seam[:, 1]))
    z0, z1 = seam[:, 2].min(), seam[:, 2].max() + 1
    half = (z1 - z0) / 2
    if half <= 1 or np.ptp(seam[:, 1]) >= half:
        return None
    tip = np.median(seam[:, 0]) + 1
    z = (xyz[:, 2] - (z1 + z0) / 2) / half
    smooth = lambda x: _smooth(np.clip(x, 0, 1))
    # Fade into the geodesic skin on the rest of the muzzle. Only the front
    # surface reaches the tip, so this cannot cut the back of the head.
    fade = (1 - smooth(np.maximum(0, tip - xyz[:, 0] - 1) / (2 * half))) * (
        1 - smooth(np.abs(xyz[:, 1] - y) / (2.5 * half))) * (
        1 - smooth(np.abs(z) - 1))
    blend = np.flatnonzero(fade > 0)
    split = (xyz[:, 1] == y) & (np.abs(z) < 1) & (fade > 0)
    below = centre[:, 1] - .1 * n[t[:, 0], 1] < y
    top_refs = np.zeros(len(p), bool)
    bottom_refs = np.zeros(len(p), bool)
    top_refs[t[~below]] = True
    bottom_refs[t[below]] = True
    copies = np.flatnonzero(split & bottom_refs & top_refs)
    remap = np.arange(len(p))
    remap[copies] = np.arange(len(copies)) + len(p)
    for a in ('p', 'n', 'c', 'j', 'w'):
        mesh[a] = np.concatenate([mesh[a], mesh[a][copies]])
    t[below] = remap[t[below]]
    index = np.r_[blend, len(p) + np.arange(len(copies))]
    original = np.r_[blend, copies]
    lower = xyz[:, 1] < y
    lower |= split & ~top_refs
    lower = np.r_[lower[blend], np.ones(len(copies), bool)]
    local = np.zeros((len(index), len(names)))
    rows = np.arange(len(index))
    for slot in range(4):
        np.add.at(local, (rows, mesh['j'][index, slot]), mesh['w'][index, slot] / 255)
    w = fade[original]
    local *= (1 - w[:, None])
    side = smooth(np.abs(z[original]))
    local[rows, np.where(lower, lips[1], lips[0])] += w * (1 - side)
    local[rows, np.where(z[original] < 0, lips[2], lips[3])] += w * side
    mesh['j'][index], mesh['w'][index] = org_rig.top4(local)
    return dict(y=int(y), tip=float(tip), z0=int(z0), z1=int(z1), duplicates=len(copies))


def line_mouth(mesh, seam, folder, names, pitch):
    """Close the slit with a strip collapsed onto its existing edge in the bind
    pose. Its colours are sampled from the supplied open mouth's frontal cavity."""
    if seam is None:
        return None
    path = Path(folder) / 'veilhound-young-standing-mouth-open'
    with np.load(path.with_suffix('.bones.npz')) as source:
        owner, lo = source['bone'], source['lo']
        colour, materials = model_surface(path.with_suffix('.glb'), owner, lo, float(source['voxel_m']))
    filled = owner != 255
    front_x = owner.shape[0] - 1 - filled[::-1].argmax(axis=0)
    y, z = np.indices(owner.shape[1:])
    front = colour[front_x, y, z]
    colours = mesh['c'][:, :3].astype(np.int32) @ [65536, 256, 1]
    cavity = filled.any(axis=0) & ~np.isin(front & 0xffffff, np.unique(colours))
    # The open-only throat, lining and teeth lie within the lip footprint.
    lip_cells = np.argwhere(np.isin(owner, [names.index('lip.' + s) for s in ('up', 'down', 'L', 'R')]))
    ymin, zmin = lip_cells.min(0)[1:]
    ymax, zmax = lip_cells.max(0)[1:]
    cavity &= (y >= ymin) & (y <= ymax) & (z >= zmin) & (z <= zmax)
    if not cavity.any():
        # A later model may reuse a body colour for the interior.
        cavity = filled.any(axis=0) & (y >= ymin) & (y <= ymax) & (z >= zmin) & (z <= zmax)
    # Index both banks of the cut by lattice coordinates. Every border vertex
    # is copied exactly, so skinning also keeps the posed curtain watertight.
    p, tri = mesh['p'], mesh['t']
    xyz = np.rint(p / pitch).astype(int)
    centre = xyz[tri].mean(axis=1) - .1 * mesh['n'][tri[:, 0]]
    banks = []
    for below in (True, False):
        selected = np.unique(tri[(centre[:, 1] < seam['y']) == below])
        near = selected[(xyz[selected, 1] == seam['y']) &
                        (np.abs(xyz[selected, 0] - seam['tip']) <= 2)]
        bank = []
        for iz in range(seam['z0'], seam['z1'] + 1):
            col = near[xyz[near, 2] == iz]
            if not len(col):
                raise ValueError('Veilhound lip paint does not trace a continuous seam')
            bank.append(col[np.argmax(xyz[col, 0])])
        banks.append(np.array(bank))
    lower, upper = banks
    if not np.array_equal(p[lower], p[upper]):
        raise ValueError('Veilhound lip banks differ in the bind pose')
    cols = len(lower) - 1
    rows = int(np.ptp(np.where(cavity)[0])) + 1
    active_z = np.flatnonzero(cavity.any(axis=0))
    zsample = np.rint(np.linspace(active_z.min(), active_z.max(), 2 * cols + 1)[1::2]).astype(int)
    samples = np.empty((rows, cols), int)
    for k, zz in enumerate(zsample):
        zz = active_z[np.argmin(abs(active_z - zz))]
        active_y = np.flatnonzero(cavity[:, zz])
        ys = np.linspace(active_y.min(), active_y.max(), 2 * rows + 1)[1::2]
        samples[:, k] = front[active_y[np.abs(active_y - ys[:, None]).argmin(1)], zz]
    top, bottom = np.zeros((cols + 1, len(names))), np.zeros((cols + 1, len(names)))
    for table, bank in ((top, upper), (bottom, lower)):
        for slot in range(4):
            np.add.at(table, (np.arange(cols + 1), mesh['j'][bank, slot]), mesh['w'][bank, slot] / 255)
    mix = np.linspace(0, 1, rows + 1)[:, None, None]
    j, w = org_rig.top4((bottom + (top - bottom) * mix).reshape(-1, len(names)))
    grid = np.arange((rows + 1) * (cols + 1)).reshape(rows + 1, cols + 1)
    corners = np.stack([grid[:-1, :-1], grid[1:, :-1], grid[1:, 1:], grid[:-1, 1:]], axis=2).reshape(-1)
    # Each sample owns a face colour. All rest triangles have zero area.
    points = p[lower][corners % (cols + 1)]
    codes = np.repeat(samples.ravel(), 4)
    rgba = np.stack([codes >> 16, codes >> 8, codes, np.full(len(codes), 255)], axis=1).astype(np.uint8)
    quads = np.arange(len(corners), dtype=np.uint32).reshape(-1, 4) + len(p)
    faces = quads[:, (0,1,2,0,2,3)].reshape(-1,3)
    for key, values in [('p', points), ('n', np.tile([1.,0.,0.], (len(points),1))), ('c', rgba),
                        ('j', j[corners]), ('w', w[corners]), ('t', faces)]:
        mesh[key] = np.concatenate([mesh[key], values.astype(mesh[key].dtype)])
    # The source cavity is matte. Map by material properties if indices differ.
    mat_map = {}
    for idx in np.unique(samples >> 24):
        material = materials[idx]
        if material not in mesh['materials']:
            mesh['materials'].append(material)
        mat_map[idx] = mesh['materials'].index(material)
    mesh['material'] = np.r_[mesh['material'], np.repeat([mat_map[c >> 24] for c in samples.ravel()], 2)]
    return dict(closure_triangles=len(faces), colours=[f'#{c & 0xffffff:06X}' for c in np.unique(samples)])


def make_motion(model_folder, age="young"):
    """Read the standing, upright and open samples. Extra inert bones may be present."""
    from scipy.spatial.transform import Rotation

    model_folder = Path(model_folder)
    def load_pose(individual, pose):
        return np.load(model_folder / f"veilhound-{individual}-{pose}.bones.npz", allow_pickle=False)

    with load_pose(age, "standing") as stand, load_pose(age, "upright") as upright:
        names = list(stand["names"])
        parents = stand["parents"]
        if list(upright["names"]) != names or not np.array_equal(parents, upright["parents"]):
            raise ValueError("Veilhound upright and standing skeletons must match")
        rest = stand["matrices"]
        bind = _transform_points(rest, stand["joints_m"])
        raised = upright["matrices"] @ np.linalg.inv(rest)

    def lip_centres(pose):
        with load_pose("young", pose) as sample:
            cells, lo, pitch = sample["bone"], sample["lo"], float(sample["voxel_m"])
            labels = list(sample["names"])
            return {n: (np.argwhere(cells == labels.index(n)).mean(axis=0) + lo + .5) * pitch
                    for n in names if n.startswith("lip.")}

    closed, opened = lip_centres("standing"), lip_centres("standing-mouth-open")
    lips = {}
    for n, center in closed.items():
        b = names.index(n)
        relative = bind[b] - bind[parents[b]]
        target = relative + opened[n] - center
        axis = np.cross(relative, target)
        angle = np.arctan2(np.linalg.norm(axis), np.dot(relative, target))
        lips[b] = axis * angle / max(1e-10, np.linalg.norm(axis))

    upright_local = raised.copy()
    for b, p in enumerate(parents):
        if p >= 0:
            upright_local[b] = np.linalg.solve(raised[p], raised[b])
    upright_turn = Rotation.from_matrix(upright_local[:, :3, :3]).as_rotvec()
    raised_joints = _transform_points(raised, bind)
    legs = {}
    for kind in ("front", "mid", "hind"):
        for side in ("L", "R"):
            labels = ["upper", "lower", "foot", "paw"] + (["toes"] if kind == "front" else [])
            legs[kind, side] = [names.index(f"{kind}.{s}.{side}") for s in labels]
    hip_height = float(np.mean([bind[ids[0], 1] for ids in legs.values()]))
    # Lower onto flexed legs first. Keep this solved posture through the
    # instant the soles release, then roll the body and tuck the limbs.
    crouch_drop = .22 * hip_height
    crouch_mats = np.broadcast_to(np.eye(4), (1, len(names), 4, 4)).copy()
    crouch_mats[:, :, 1, 3] = -crouch_drop
    for ids in legs.values():
        _leg_ik(crouch_mats, bind, ids, bind[None, ids[3]], np.eye(3)[None], np.eye(4)[None])
    crouch_turn = np.zeros((len(names), 3))
    for ids in legs.values():
        for b in ids:
            local_r = crouch_mats[0, parents[b], :3, :3].T @ crouch_mats[0, b, :3, :3]
            crouch_turn[b] = Rotation.from_matrix(local_r).as_euler("xyz", degrees=True)
    clips = {}
    lengths = {"rest": 3.0, "walk": .9, "run": .6, "graze": 1.8, "asleep": 3.6,
               "lie-down": 1.5, "get-up": 1.5, "upright": 2.8, "rise": 1.5,
               "settle": 1.5, "display": 1.8, "howl": 2.4}
    for name, duration in lengths.items():
        fps = 60
        loop = name not in ("lie-down", "get-up", "rise", "settle")
        count = round(duration * fps) + int(not loop)
        u = np.arange(count) / (duration * fps)
        wave = np.sin(2 * np.pi * u)
        root = np.zeros((count, 3))
        angles = np.zeros((count, len(names), 3))
        speed, gape = None, np.zeros(count)
        contacts = {}
        def turn(bone, axis, value):
            angles[:, names.index(bone), axis] += value

        elevation = np.zeros(count)
        if name in ("upright", "display"):
            elevation[:] = 1
        elif name in ("rise", "settle"):
            elevation = _smooth(u if name == "rise" else 1 - u)
        sleep = np.zeros(count)
        crouch = np.zeros(count)
        if name == "asleep":
            sleep[:] = 1
            crouch[:] = 1
        elif name in ("lie-down", "get-up"):
            progress = u if name == "lie-down" else 1 - u
            crouch = _smooth(progress / .38)
            sleep = _smooth((progress - .38) / .62)

        if name in ("walk", "run"):
            running = name == "run"
            stride = hip_height * (1.55 if running else .83)
            speed = stride / duration
            # Leave reach for both the forward plant and the backward toe-off.
            root[:, 1] = hip_height * ((-.115 if running else -.075) +
                                       (.045 * np.sin(2 * np.pi * (u - .08)) if running else .012 * np.cos(4 * np.pi * u)))
            turn("spine.4", 2, (2.2 if running else .65) * wave)
            turn("head", 2, -1.4 * wave)
            turn("tail.2", 1, (3 if running else 2) * wave)
        elif name == "graze":
            # The coarse feed has two alternating 0.4 s tears and a final swallow.
            keys = (0, .4, .7, 1.1, 1.5, 1.8)
            t = u * duration
            dip = _cue(t, keys, (1, .77, 1, .77, .56, 1))
            root[:, 1] = -hip_height * .12
            turn("root", 2, -10.0)
            turn("spine.4", 2, -8 * dip)
            for bone in ("chest.1", "neck.1", "neck.2", "neck.3"):
                turn(bone, 2, -8.5 * dip)
            turn("head", 2, -6 * dip)
            turn("head", 0, _cue(t, keys, (0, 16, 0, -16, 0, 0)))
            gape = _cue(t, keys, (.9, .2, .9, .15, .04, .9))
        elif name in ("asleep", "lie-down", "get-up"):
            # Roll about the long axis onto the right flank with the six limbs
            # flexed. The actual skinned flank sets the support plane downstream.
            turn("root", 0, 86 * sleep)
            root[:, 1] = -crouch_drop * crouch - (hip_height * .63 - crouch_drop) * sleep
            angles += (crouch * (1 - sleep))[:, None, None] * crouch_turn
            for i in range(1, 7):
                turn(f"tail.{i}", 2, -16 * sleep)
            for bone in ("neck.1", "neck.3", "head"):
                turn(bone, 2, -8 * sleep)
            for (kind, side), ids in legs.items():
                fold = {"front": -25, "mid": 30, "hind": 47}[kind]
                if side == "R":
                    angles[:, ids[0], 0] += (24 if kind == "front" else 14) * sleep
                angles[:, ids[0], 2] += fold * sleep
                angles[:, ids[1], 2] -= fold * 1.5 * sleep
                angles[:, ids[2], 2] += fold * sleep
            if name == "asleep":
                turn("neck.2", 2, 1.6 * wave)
                turn("chest.2", 2, .8 * wave)
        elif name == "display":
            flare = .5 - .5 * np.cos(2 * np.pi * u)
            for side, sign in (("R", 1), ("L", -1)):
                turn(f"front.upper.{side}", 0, -sign * (28 + 12 * flare))
                turn(f"front.upper.{side}", 2, 20 + 10 * flare)
            turn("neck.3", 2, -8 - 4 * flare)
            gape = .5 + .5 * flare
        elif name == "howl":
            held = .9 - .1 * np.cos(2 * np.pi * u)
            for bone, angle in (("neck.2", 12), ("neck.3", 12), ("neck.4", 10), ("head", 16)):
                turn(bone, 2, angle * held)
            gape = held
        elif name in ("rest", "upright"):
            if name == "rest":
                turn("chest.1", 2, 1.5 * wave)
                turn("chest.2", 2, -.65 * wave)
            turn("neck.2", 2, 1.1 * wave)
            turn("head", 1, (7 if name == "upright" else 2.2) * wave)
            turn("tail.2", 1, 2.2 * wave)
            turn("tail.4", 1, 2 * wave)

        local = np.broadcast_to(np.eye(4), (count, len(names), 4, 4)).copy()
        up_r = Rotation.from_rotvec((elevation[:, None, None] * upright_turn).reshape(-1, 3))
        motion_r = Rotation.from_euler("xyz", angles.reshape(-1, 3), degrees=True)
        local[..., :3, :3] = (up_r * motion_r).as_matrix().reshape(count, len(names), 3, 3)
        local[..., :3, 3] = bind - (local[..., :3, :3] @ bind[..., None])[..., 0]
        for b, swing in lips.items():
            # Open about the head to spread the four lip joints radially at fixed
            # head-to-lip length. The sealed standing skin has no interior teeth.
            if np.any(gape):
                r = Rotation.from_rotvec(gape[:, None] * swing).as_matrix()
                p = bind[parents[b]]
                local[:, b, :3, :3] = r
                local[:, b, :3, 3] = p - (r @ p[:, None])[..., 0]
        local[:, 0, :3, 3] += root
        mats = local.copy()
        for b, p in enumerate(parents):
            if p >= 0:
                mats[:, b] = mats[:, p] @ local[:, b]
        for (kind, side), ids in legs.items():
            paw = ids[3]
            target = np.broadcast_to(bind[paw], (count, 3)).copy()
            planted = np.ones(count, dtype=bool)
            if name in ("walk", "run"):
                if running:
                    offset = {"hind": 0, "mid": .19, "front": .40}[kind] + (.025 if side == "R" else 0.)
                    duty = .41
                else:
                    offset = .5 * ((kind == "mid") ^ (side == "R"))
                    duty = .58
                phase = (u + offset) % 1.
                swing = np.clip((phase - duty) / (1. - duty), 0., 1.)
                # Linear world lock throughout stance. Zero-acceleration end
                # points of the swing restore the same touchdown velocity.
                excursion = duty / 2 - phase + swing**3 * (10 + swing * (-15 + 6 * swing))
                target[:, 0] = .8 * bind[ids[0], 0] + .2 * bind[paw, 0] + stride * excursion
                target[:, 1] += hip_height * (.23 if running else .13) * np.sin(np.pi * swing)**2
                planted = phase <= duty
            elif name in ("rise", "settle") and kind != "front":
                progress = u if name == "rise" else 1 - u
                start = {("mid", "R"): .06, ("hind", "L"): .20, ("mid", "L"): .48, ("hind", "R"): .62}[kind, side]
                step = np.clip((progress - start) / .31, 0, 1)
                target += _smooth(step)[:, None] * (raised_joints[paw] - bind[paw])
                target[:, 1] += .075 * hip_height * np.sin(np.pi * step)**2
                planted = (step == 0) | (step == 1)
            elif name not in ("rest", "graze"):
                if name in ("upright", "display", "rise", "settle") and kind == "front":
                    planted = elevation < 1e-4
                elif name in ("lie-down", "get-up", "asleep"):
                    # Plant throughout the first crouch. During the subsequent
                    # roll the soles release and the right flank takes weight.
                    planted = sleep == 0
                    if np.any(planted):
                        sub = mats[planted].copy()
                        toe = local[planted, ids[4]] if len(ids) == 5 else None
                        _leg_ik(sub, bind, ids, target[planted], np.eye(3), toe)
                        mats[np.ix_(planted, ids)] = sub[:, ids]
                contacts[paw] = planted
                continue
            paw_r = np.broadcast_to(np.eye(3), (count, 3, 3)).copy()
            if name in ("rise", "settle"):
                turn_vec = Rotation.from_matrix(raised[paw, :3, :3]).as_rotvec()
                paw_r = Rotation.from_rotvec(elevation[:, None] * turn_vec).as_matrix()
            toe_local = local[:, ids[4]] if len(ids) == 5 else None
            _leg_ik(mats, bind, ids, target, paw_r, toe_local, name in ("rise", "settle"))
            contacts[paw] = planted
        clips[name] = dict(matrices=mats.astype(np.float32), fps=fps, loop=loop, speed_mps=speed, contacts=contacts)
    return bind, clips


# A glTF node uses a local transform in metres. FRIG stores a world-space
# skinning map. The native voxel model also reflects z when it writes glTF.
_GLTF_AXES = np.diag([1., 1., -1., 1.])
_GLTF_COMPONENTS = {5120: 'i1', 5121: 'u1', 5122: '<i2', 5123: '<u2', 5125: '<u4', 5126: '<f4'}
_GLTF_WIDTH = {'SCALAR': 1, 'VEC2': 2, 'VEC3': 3, 'VEC4': 4, 'MAT4': 16}


class GlbData:
    """Packed glTF accessors, including the strides and offsets Blender uses."""

    def __init__(self, doc=None, blob=b''):
        self.doc = doc if doc is not None else {
            'asset': {'version': '2.0', 'generator': 'Cubarium Veilhound rig'},
            'bufferViews': [], 'accessors': []}
        self.blob = blob if doc is not None else bytearray()

    @classmethod
    def read(cls, path):
        data = path.read_bytes()
        magic, version, size, n, kind = struct.unpack_from('<4sIII4s', data)
        if (magic, version, size, kind) != (b'glTF', 2, len(data), b'JSON'):
            raise ValueError(f'{path}: expected a binary glTF 2.0')
        doc = json.loads(data[20:20+n])
        size, kind = struct.unpack_from('<I4s', data, 20+n)
        if kind != b'BIN\0' or size + 28 + n != len(data):
            raise ValueError(f'{path}: invalid GLB binary chunk')
        return cls(doc, memoryview(data)[28+n:])

    def add(self, data, component, shape, target=None, bounds=False, normalized=False):
        array = np.ascontiguousarray(data, dtype=_GLTF_COMPONENTS[component])
        self.blob.extend(b'\0' * (-len(self.blob) % 4))
        view = {'buffer': 0, 'byteOffset': len(self.blob), 'byteLength': array.nbytes}
        if target is not None:
            view['target'] = target
        self.doc['bufferViews'].append(view)
        self.blob.extend(memoryview(array).cast('B'))
        acc = {'bufferView': len(self.doc['bufferViews']) - 1, 'componentType': component,
               'count': len(array), 'type': shape}
        if bounds:
            acc.update(min=np.atleast_1d(array.min(0)).tolist(), max=np.atleast_1d(array.max(0)).tolist())
        if normalized:
            acc['normalized'] = True
        self.doc['accessors'].append(acc)
        return len(self.doc['accessors']) - 1

    def get(self, idx):
        acc = self.doc['accessors'][idx]
        width = _GLTF_WIDTH[acc['type']]
        dtype = np.dtype(_GLTF_COMPONENTS[acc['componentType']])
        if 'sparse' in acc or 'bufferView' not in acc:
            raise ValueError('Use ordinary, uncompressed accessors for the Veilhound skin and clips')
        view = self.doc['bufferViews'][acc['bufferView']]
        size = acc['count']
        offset = view.get('byteOffset', 0) + acc.get('byteOffset', 0)
        stride = view.get('byteStride', width * dtype.itemsize)
        if view['buffer'] != 0 or acc.get('byteOffset', 0) + (size-1)*stride + width*dtype.itemsize > view['byteLength']:
            raise ValueError('glTF accessor exceeds its embedded buffer view')
        values = np.ndarray((size, width), dtype, self.blob, offset, (stride, dtype.itemsize))
        if acc.get('normalized', False):
            return np.maximum(values.astype(float) / np.iinfo(dtype).max, -1.)
        return values

    def write(self, path):
        self.blob.extend(b'\0' * (-len(self.blob) % 4))
        self.doc['buffers'] = [{'byteLength': len(self.blob)}]
        data = json.dumps(self.doc, separators=(',', ':'), allow_nan=False).encode()
        data += b' ' * (-len(data) % 4)
        with path.open('wb') as file:
            file.write(struct.pack('<4sIII4s', b'glTF', 2, 28+len(data)+len(self.blob), len(data), b'JSON'))
            file.write(data)
            file.write(struct.pack('<I4s', len(self.blob), b'BIN\0'))
            file.write(self.blob)


def write_rigged_glb(path, names, parents, bind_joints, mesh, clips, unit):
    from scipy.spatial.transform import Rotation
    glb = GlbData()
    doc = glb.doc
    mirror = _GLTF_AXES.diagonal()[:3]
    bind = np.tile(np.eye(4), (len(names), 1, 1))
    bind[:, :3, 3] = np.asarray(bind_joints) * mirror
    # Orient the bone's local Y along its first child. Blender uses that axis
    # for its editable bones. Leaf joints continue their parent's direction.
    for b, parent in enumerate(parents):
        children = np.flatnonzero(np.asarray(parents) == b)
        direction = (bind[children[0], :3, 3] - bind[b, :3, 3] if len(children)
                     else bind[b, :3, 3] - bind[max(0, parent), :3, 3])
        if np.linalg.norm(direction) < 1e-8:
            continue
        y = direction / np.linalg.norm(direction)
        reference = np.eye(3)[np.argmin(np.abs(y))]
        x = np.cross(y, reference)
        x /= np.linalg.norm(x)
        bind[b, :3, :3] = np.stack([x, y, np.cross(x, y)], axis=1)
    inv_bind = np.linalg.inv(bind)
    rel = bind.copy()
    for b, parent in enumerate(parents):
        if parent >= 0:
            rel[b] = inv_bind[parent] @ bind[b]

    colours = mesh['c'].astype(float) / 255.
    rgb = colours[:, :3]
    linear = np.where(rgb <= .04045, rgb/12.92, ((rgb+.055)/1.055)**2.4)
    attrs = {
        'POSITION': glb.add(mesh['p'] * mirror, 5126, 'VEC3', 34962, bounds=True),
        'NORMAL': glb.add(mesh['n'] * mirror, 5126, 'VEC3', 34962),
        'COLOR_0': glb.add(np.column_stack([linear, colours[:, 3]]), 5126, 'VEC4', 34962),
        'JOINTS_0': glb.add(mesh['j'], 5121, 'VEC4', 34962),
        'WEIGHTS_0': glb.add(mesh['w'], 5121, 'VEC4', 34962, normalized=True)}
    primitives = []
    mat_ids = mesh.get('material', np.zeros(len(mesh['t']), int))
    for material in np.unique(mat_ids):
        tri = mesh['t'][mat_ids == material, ::-1].ravel()
        primitives.append({'attributes': attrs, 'indices': glb.add(tri, 5125, 'SCALAR', 34963),
                           'material': int(material)})
    metadata = {k: {'loop': bool(c['loop']), **({'speed_mps': float(c['speed_mps'])}
                if c.get('speed_mps') is not None else {})} for k, c in clips.items()}
    extras = {'voxel_m': float(unit), 'veilhound_clips': json.dumps(metadata)}
    nodes = [{'name': path.stem, 'mesh': 0, 'skin': 0, 'extras': extras}]
    for b, name in enumerate(names):
        node = {'name': str(name), 'translation': rel[b, :3, 3].tolist(),
                'rotation': Rotation.from_matrix(rel[b, :3, :3]).as_quat().tolist()}
        kids = (np.flatnonzero(np.asarray(parents) == b) + 1).tolist()
        if kids:
            node['children'] = kids
        nodes.append(node)
    roots = (np.flatnonzero(np.asarray(parents) < 0) + 1).tolist()
    doc.update(scene=0, scenes=[{'nodes': [0] + roots}], nodes=nodes,
               meshes=[{'name': path.stem, 'primitives': primitives}],
               materials=mesh.get('materials', [{'name': 'veilhound', 'pbrMetallicRoughness':
                         {'metallicFactor': 0., 'roughnessFactor': 1.}}]),
               skins=[{'name': 'veilhound-skeleton', 'joints': list(range(1, len(names)+1)),
                       **({'skeleton': roots[0]} if len(roots) == 1 else {}),
                       'inverseBindMatrices': glb.add(inv_bind.transpose(0, 2, 1), 5126, 'MAT4')}],
               animations=[])
    for name, clip in clips.items():
        frames = clip['matrices']
        if clip['loop']:
            frames = np.concatenate((frames, frames[:1]))
        clock = glb.add(np.arange(len(frames))/clip['fps'], 5126, 'SCALAR', bounds=True)
        world = _GLTF_AXES @ frames @ _GLTF_AXES @ bind
        local = world.copy()
        for b, parent in enumerate(parents):
            if parent >= 0:
                local[:, b] = np.linalg.solve(world[:, parent], world[:, b])
        anim = {'name': name, 'channels': [], 'samplers': [], 'extras': metadata[name]}
        for b, seq in enumerate(local.transpose(1, 0, 2, 3)):
            quat = Rotation.from_matrix(seq[:, :3, :3]).as_quat()
            # The sign is arbitrary for the rotation but matters to key interpolation.
            sign = np.where((quat[1:] * quat[:-1]).sum(1) < 0., -1., 1.)
            quat[1:] *= np.cumprod(sign)[:, None]
            for prop, vals in [('translation', seq[:, :3, 3]), ('rotation', quat)]:
                ref = np.asarray(nodes[b+1][prop])
                if prop == 'rotation' and quat[0] @ ref < 0:
                    ref = -ref
                if np.max(np.abs(vals-ref)) < 1e-7 and (b != 0 or prop != 'rotation'):
                    continue
                out = glb.add(vals, 5126, 'VEC4' if prop == 'rotation' else 'VEC3')
                anim['channels'].append({'sampler': len(anim['samplers']), 'target': {'node': b+1, 'path': prop}})
                anim['samplers'].append({'input': clock, 'output': out, 'interpolation': 'LINEAR'})
        doc['animations'].append(anim)
    glb.write(path)


def gltf_sample(times, values, prop, interp, clock):
    """Evaluate glTF STEP, linear/spherical and cubic-Hermite TRS samplers."""
    from scipy.spatial.transform import Rotation, Slerp
    if len(times) == 0 or np.any(np.diff(times) <= 0):
        raise ValueError('glTF key times must increase')
    cubic = interp == 'CUBICSPLINE'
    if cubic:
        values = values.reshape(len(times), 3, -1)
    if len(times) == 1:
        return np.broadcast_to(values[0, 1] if cubic else values[0], (len(clock), values.shape[-1]))
    clock = np.clip(clock, times[0], times[-1])
    if interp == 'LINEAR' and prop == 'rotation':
        return Slerp(times, Rotation.from_quat(values))(clock).as_quat()
    left = np.searchsorted(times, clock, side='right') - 1
    if interp == 'STEP':
        return values[left]
    left = np.clip(left, 0, len(times)-2)
    dt = (times[left+1] - times[left])[:, None]
    t = (clock[:, None] - times[left, None])/dt
    if interp == 'LINEAR':
        return values[left]*(1-t) + values[left+1]*t
    if cubic:
        return ((2*t**3-3*t*t+1)*values[left, 1] + (t**3-2*t*t+t)*dt*values[left, 2] +
                (-2*t**3+3*t*t)*values[left+1, 1] + (t**3-t*t)*dt*values[left+1, 0])
    raise ValueError(f'Unknown glTF interpolation {interp}')


def gltf_node_matrices(nodes, hierarchy, varying=None, count=1):
    """Parent-first FK includes the mesh and any non-joint armature/scene parents."""
    from scipy.spatial.transform import Rotation
    varying = varying or {}
    worlds = np.empty((count, len(nodes), 4, 4))
    for i, parent in hierarchy:
        node = nodes[i]
        if 'matrix' in node:
            local = np.asarray(node['matrix']).reshape(4, 4).T
        else:
            local = np.tile(np.eye(4), (count, 1, 1))
            t = varying.get((i, 'translation'), node.get('translation', [0, 0, 0]))
            q = varying.get((i, 'rotation'), node.get('rotation', [0, 0, 0, 1]))
            s = varying.get((i, 'scale'), node.get('scale', [1, 1, 1]))
            local[:, :3, 3] = t
            local[:, :3, :3] = Rotation.from_quat(q).as_matrix() * np.asarray(s)[..., None, :]
        worlds[:, i] = local if parent < 0 else worlds[:, parent] @ local
    return worlds


def gltf_influences(glb, attrs, remap):
    indices, amounts = [], []
    for channel in sorted(k[7:] for k in attrs if k.startswith('JOINTS_')):
        js = glb.get(attrs['JOINTS_' + channel])
        ws = glb.get(attrs['WEIGHTS_' + channel]).astype(float)
        if js.max() >= len(remap) or (ws < 0).any() or not np.isfinite(ws).all():
            raise ValueError('Invalid joint influence')
        indices.append(remap[js])
        amounts.append(ws)
    j, w = np.hstack(indices), np.hstack(amounts)
    if w.shape[1] > 4:
        best = np.argsort(-w, axis=1, kind='stable')[:, :4]
        j, w = np.take_along_axis(j, best, 1), np.take_along_axis(w, best, 1)
    # Largest remainders, as in rodin_frig.frig_mesh. Preserve slot ordering on ties.
    total = w.sum(1, keepdims=True)
    if np.any(total <= 0):
        raise ValueError('Edited mesh contains vertices without joint weights')
    w = w * (255/total)
    quant = np.floor(w).astype(int)
    rank = np.argsort(-(w-quant), axis=1, kind='stable')
    missing = 255-quant.sum(1)
    for k in range(4):
        quant[np.arange(len(j)), rank[:, k]] += missing > k
    return j.astype('u1'), quant.astype('u1')


def read_rigged_glb(path):
    """Read Blender's ordinary triangle/vertex-colour skin and sample its animations at 60 Hz."""
    glb = GlbData.read(path)
    doc, mirror = glb.doc, _GLTF_AXES.diagonal()[:3]
    nodes = doc['nodes']
    meshes = [i for i, n in enumerate(nodes) if 'mesh' in n and 'skin' in n]
    if len(meshes) != 1:
        raise ValueError('Expected one Veilhound skinned mesh object in the GLB')
    node_idx = meshes[0]
    mesh_node = nodes[node_idx]
    skin = doc['skins'][mesh_node['skin']]
    original = skin['joints']
    if not 1 <= len(original) <= 64 or len(set(original)) != len(original):
        raise ValueError('Expected 1 to 64 distinct joints in the Veilhound skin')
    ancestor = {c: i for i, n in enumerate(nodes) for c in n.get('children', [])}
    hierarchy = []
    def visit(i, parent):
        hierarchy.append((i, parent))
        for child in nodes[i].get('children', []):
            visit(child, i)
    for i in range(len(nodes)):
        if i not in ancestor:
            visit(i, -1)
    # Blender can insert non-joint parents or reorder its skin.joints array.
    def parent_joint(i):
        parent = ancestor.get(i, -1)
        while parent >= 0 and parent not in original:
            parent = ancestor.get(parent, -1)
        return parent
    ordered = []
    for i in original:
        stack = []
        while i >= 0 and i not in ordered:
            stack.append(i)
            i = parent_joint(i)
        ordered.extend(reversed(stack))
    parents = np.array([ordered.index(parent_joint(i)) if parent_joint(i) >= 0 else -1 for i in ordered])
    names = [nodes[i].get('name', f'joint-{i}') for i in ordered]
    remap = np.array([ordered.index(i) for i in original])
    rest = gltf_node_matrices(nodes, hierarchy)[0]
    model = rest[node_idx]
    model_inv = np.linalg.inv(model)
    if 'inverseBindMatrices' in skin:
        ibm = glb.get(skin['inverseBindMatrices']).reshape(-1, 4, 4).transpose(0, 2, 1)[np.argsort(remap)]
    else:
        ibm = np.tile(np.eye(4), (len(ordered), 1, 1))
    joints = (model @ np.linalg.inv(ibm))[:, :3, 3] * mirror
    parts = {k: [] for k in ('p', 'n', 'c', 'j', 'w', 't', 'material')}
    offsets, count = {}, 0
    materials = doc.get('materials', [])
    for prim in doc['meshes'][mesh_node['mesh']]['primitives']:
        if prim.get('mode', 4) != 4 or prim.get('targets'):
            raise ValueError('Expected skeletal triangle primitives')
        attrs = prim['attributes']
        material = prim.get('material', -1)
        pbr = materials[material].get('pbrMetallicRoughness', {}) if material >= 0 else {}
        if 'baseColorTexture' in pbr:
            raise ValueError('Veilhound FRIG export requires vertex colours or solid base colour')
        factor = pbr.get('baseColorFactor', [1., 1., 1., 1.])
        key = (tuple(sorted(attrs.items())), tuple(factor))
        if key not in offsets:
            pos = glb.get(attrs['POSITION'])
            parts['p'].append((pos @ model[:3, :3].T + model[:3, 3]) * mirror)
            normals = glb.get(attrs['NORMAL']) @ model_inv[:3, :3] if 'NORMAL' in attrs else np.zeros_like(pos)
            parts['n'].append(normals * mirror / np.maximum(np.linalg.norm(normals, axis=1, keepdims=True), 1e-20))
            cols = np.ones((len(pos), 4))
            if 'COLOR_0' in attrs:
                src = glb.get(attrs['COLOR_0'])
                cols[:, :src.shape[1]] = src
            cols = np.clip(cols * factor, 0, 1)
            rgb = cols[:, :3].copy()
            cols[:, :3] = np.where(rgb <= .0031308, 12.92*rgb, 1.055*rgb**(1/2.4)-.055)
            parts['c'].append(np.rint(cols*255).astype('u1'))
            js, ws = gltf_influences(glb, attrs, remap)
            parts['j'].append(js)
            parts['w'].append(ws)
            offsets[key], count = count, count+len(pos)
        tri = (glb.get(prim['indices']).ravel() if 'indices' in prim else
               np.arange(doc['accessors'][attrs['POSITION']]['count'])).reshape(-1, 3)
        # glTF triangles face out. Reflecting z reverses handedness.
        if np.linalg.det(model[:3, :3]) > 0:
            tri = tri[:, ::-1]
        parts['t'].append(tri.astype(np.int64) + offsets[key])
        parts['material'].append(np.full(len(tri), max(material, 0), int))
    mesh = {k: np.concatenate(v) for k, v in parts.items()}
    meta = mesh_node.get('extras', {})
    unit = meta.get('voxel_m')
    if unit is None:
        # Blender's default export drops custom properties. Deduce voxel pitch
        # from the median shortest triangle edge on the original voxel lattice.
        points = mesh['p'][mesh['t']]
        sides = np.linalg.norm(points-np.roll(points, 1, axis=1), axis=2).min(1)
        unit = float(np.median(sides[sides > 0]))
    if not np.isfinite(unit) or unit <= 0:
        raise ValueError('Invalid model voxel pitch')
    metadata = json.loads(meta.get('veilhound_clips', '{}'))
    clips = {}
    for ai, anim in enumerate(doc.get('animations', [])):
        name = anim.get('name', f'clip-{ai}')
        if name in clips:
            raise ValueError(f'Duplicate glTF animation name {name}')
        samplers = anim['samplers']
        spans = [glb.get(s['input']).ravel() for s in samplers]
        start, end = min(t[0] for t in spans), max(t[-1] for t in spans)
        # Preserve the last sample for a one-shot. Drop a loop's duplicate
        # endpoint so FRIG's last-to-first interval lasts a single frame.
        steps = int(round(float(end-start)*60))
        clock = np.minimum(start+np.arange(steps+1)/60, end)
        clock[-1] = end
        varying = {}
        for channel in anim['channels']:
            target = channel['target']
            prop = target['path']
            if prop not in ('translation', 'rotation', 'scale'):
                raise ValueError(f'Veilhound clip {name} contains unsupported channel {prop}')
            sid = channel['sampler']
            s = samplers[sid]
            varying[(target['node'], prop)] = gltf_sample(spans[sid], glb.get(s['output']),
                                                          prop, s.get('interpolation', 'LINEAR'), clock)
        world = gltf_node_matrices(nodes, hierarchy, varying, len(clock))[:, ordered]
        matrices = (_GLTF_AXES @ world @ ibm @ model_inv @ _GLTF_AXES).astype('<f4')
        properties = {**metadata.get(name, {}), **anim.get('extras', {})}
        loop = bool(properties.get('loop', np.allclose(matrices[-1], matrices[0], atol=1e-4)))
        if loop and steps and np.allclose(matrices[-1], matrices[0], rtol=0, atol=1e-4):
            matrices = matrices[:-1]
        clips[name] = dict(matrices=matrices, fps=60, loop=loop, speed_mps=properties.get('speed_mps'))
    return names, parents, joints, mesh, clips, float(unit)


# Orthographic previews of the exported FRIG1 triangles. Camera and background
# match the model sheet; labels sit outside the render area.


def preview_camera(yaw, elevation):
    a, b = np.deg2rad([yaw, elevation])
    right = np.array([np.cos(a), 0., np.sin(a)])
    up = np.array([-np.sin(a) * np.sin(b), np.cos(b), np.cos(a) * np.sin(b)])
    return np.array([right, up, np.cross(right, up)], dtype='f4')


def preview_font(size, bold=False):
    try:
        return ImageFont.truetype('DejaVuSans-Bold.ttf' if bold else 'DejaVuSans.ttf', size)
    except OSError:
        return ImageFont.load_default(size=size)


class PreviewStage:
    """Windowless EGL framebuffer. All frames of a clip share one registration."""
    cameras = (preview_camera(38, 45), preview_camera(0, 0))
    panel = (27, 17, 76)
    ink = (236, 230, 255)
    quiet = (194, 185, 230)
    band = (46, 30, 120)

    def __init__(self, ctx, folder, width, height):
        import moderngl
        self.ctx, self.folder = ctx, folder
        self.width, self.height = width, height
        self.spec = json.loads((folder / 'rig.json').read_text())
        self.nb = len(self.spec['bones'])
        mesh = self.spec['meshes'][0]
        raw = (folder / mesh['file']).read_bytes()
        count, stride = mesh['vertices'], self.spec.get('vertex_stride', 32)
        # Preserve FRIG1's interleaved UNORM and integer attributes on upload.
        vertex = ctx.buffer(raw[:count * stride])
        index = ctx.buffer(raw[count * stride:])
        self.program = ctx.program(vertex_shader='''
            #version 330
            in vec3 p;
            in vec4 colour;
            in uvec4 joints;
            in vec4 weights;
            uniform mat4 skin[64];
            uniform mat4 camera;
            out vec3 rgb;
            out vec3 world;
            void main() {
                mat4 m = skin[joints.x]*weights.x + skin[joints.y]*weights.y
                       + skin[joints.z]*weights.z + skin[joints.w]*weights.w;
                world = (m * vec4(p, 1.)).xyz;
                gl_Position = camera * vec4(world, 1.);
                rgb = colour.rgb;
            }
        ''', fragment_shader='''
            #version 330
            in vec3 rgb;
            in vec3 world;
            out vec4 fragment;
            void main() {
                vec3 normal = -normalize(cross(dFdx(world), dFdy(world)));
                float light = max(dot(normal, normalize(vec3(.4, .9, -.45))), 0.);
                fragment = vec4(rgb * (.77 + .23 * light), 1.);
            }
        ''')
        layout = '3f 4f1 4u1 4f1' + (f' {stride - 24}x' if stride > 24 else '')
        self.vao = ctx.vertex_array(self.program, [(vertex, layout, 'p', 'colour', 'joints', 'weights')], index)
        self.fbo = ctx.simple_framebuffer((2 * width, height), components=4, samples=4)
        self.resolved = ctx.simple_framebuffer((2 * width, height), components=4)
        self.fbo.use()
        ctx.enable(moderngl.DEPTH_TEST)
        self.palette = np.tile(np.eye(4, dtype='f4'), (64, 1, 1))
        # A subset is sufficient for framing. The draw always uses the full mesh.
        step = max(1, count // 12000)
        self.points = np.ndarray((count, 3), '<f4', raw, 0, (stride, 4))[::step].copy()
        self.joints = np.ndarray((count, 4), 'u1', raw, 16, (stride, 1))[::step].copy()
        self.weights = np.ndarray((count, 4), 'u1', raw, 20, (stride, 1))[::step] / 255.

    def load(self, clip):
        frames = np.fromfile(self.folder / clip['file'], '<f4').reshape(clip['frames'], self.nb, 4, 4)
        bounds = [[], []]
        for i in np.linspace(0, len(frames) - 1, min(17, len(frames)), dtype=int):
            matrix = frames[i, self.joints].transpose(0, 1, 3, 2)
            blend = np.einsum('nj,njxy->nxy', self.weights, matrix)
            points = np.einsum('nij,nj->ni', blend[:, :3, :3], self.points) + blend[:, :3, 3]
            for box, basis in zip(bounds, self.cameras):
                q = points @ basis.T
                box.extend([q.min(axis=0), q.max(axis=0)])
        boxes = [(np.min(box, axis=0), np.max(box, axis=0)) for box in bounds]
        ppm = min(min(self.width / (hi[0] - lo[0]), self.height / (hi[1] - lo[1]))
                  for lo, hi in boxes) * .88
        self.views = []
        for (lo, hi), basis in zip(boxes, self.cameras):
            centre = (lo + hi) / 2
            scale = np.array([2 * ppm / self.width, 2 * ppm / self.height, 1 / max(hi[2] - lo[2], .01)])
            view = np.eye(4, dtype='f4')
            view[:3, :3] = basis * scale[:, None]
            view[:3, 3] = -centre * scale
            self.views.append(view)
        # Floor plane at y=0; side view reduces to a baseline. Grid step is 25 cm.
        self.back = Image.new('RGB', (2 * self.width, self.height), self.panel)
        for k, view in enumerate(self.views):
            tile = Image.new('RGB', (self.width, self.height), self.panel)
            draw = ImageDraw.Draw(tile)
            def pixel(x, z):
                q = view @ [x, 0, z, 1]
                return ((q[0] + 1) * self.width / 2, (1 - q[1]) * self.height / 2)
            span = max(1., np.max(np.abs(self.points)) * 4)
            for u in np.arange(-np.ceil(span), np.ceil(span) + .1, .25):
                draw.line([pixel(u, -span), pixel(u, span)], fill=(45, 35, 91))
                draw.line([pixel(-span, u), pixel(span, u)], fill=(45, 35, 91))
            self.back.paste(tile, (k * self.width, 0))
        return frames

    def frame(self, matrices):
        self.palette[:self.nb] = matrices  # already column-major on disk
        self.program['skin'].write(self.palette.tobytes())
        self.fbo.clear()
        for i, view in enumerate(self.views):
            self.ctx.viewport = (i * self.width, 0, self.width, self.height)
            self.program['camera'].write(view.T.copy().tobytes())
            self.vao.render()
        self.ctx.copy_framebuffer(self.resolved, self.fbo)
        model = Image.frombytes('RGBa', self.back.size, self.resolved.read(components=4),
                                'raw', 'RGBa', 0, -1).convert('RGBA')
        result = self.back.copy()
        result.paste(model, mask=model.getchannel('A'))
        return result


def preview_sheet(stage, destination):
    clips = stage.spec['clips']
    w, h = stage.width, stage.height
    label, top, row = 202, 134, h + 34
    sheet = Image.new('RGB', (label + 6*w, top + row*len(clips)), stage.panel)
    draw = ImageDraw.Draw(sheet)
    draw.rectangle((0, 0, sheet.width, 89), fill=stage.band)
    draw.text((18, 12), 'Veilhound  /  motion studies', font=preview_font(42, True), fill=stage.ink)
    draw.text((20, 65), 'Young adult   ·   placeholder clips   ·   60 fps', font=preview_font(17), fill=stage.quiet)
    for k in range(3):
        for view, title in enumerate(('Game  /  45°', 'Side')):
            draw.text((label + (2*k + view)*w + 14, 98), title,
                      font=preview_font(23, True), fill=stage.ink)
    for j, clip in enumerate(clips):
        y = top + row*j
        frames = stage.load(clip)
        fps, n = clip['fps'], len(frames)
        size = 24 if len(clip['name']) > 10 else 27
        draw.rectangle((0, y, label-1, y+row-1), fill=(34, 23, 82))
        draw.text((16, y+21), clip['name'], font=preview_font(size, True), fill=stage.ink)
        draw.text((16, y+65), f'{n/fps:.2f} s', font=preview_font(20), fill=stage.quiet)
        draw.text((16, y+94), 'Loop' if clip['loop'] else 'One-shot', font=preview_font(16), fill=stage.quiet)
        # Show the feeding reach, first tear and swallow, and the onset and
        # maximum of symmetric displays. One-shots include exact endpoints.
        phases = {'graze': (0, 2/9, 5/6), 'display': (0, .25, .5),
                  'howl': (0, .25, .5), 'rest': (0, .25, .75),
                  'upright': (0, .25, .75), 'asleep': (0, .25, .75)}
        ticks = [int(n*p) for p in phases.get(clip['name'], (0, 1/3, 2/3))]
        if not clip['loop']:
            ticks = [0, n//2, n-1]
        for k, i in enumerate(ticks):
            x = label + 2*w*k
            sheet.paste(stage.frame(frames[i]), (x, y))
            draw.text((x + 14, y+h+3), f'{i/fps:.2f} s', font=preview_font(18), fill=stage.quiet)
            draw.line((x, y, x, y+row-1), fill=(72, 60, 120))
        draw.line((0, y, sheet.width, y), fill=(86, 75, 130))
    sheet.save(destination)


def preview_video(stage, clip, destination):
    frames = stage.load(clip)
    w, h = stage.width, stage.height
    header, footer = 66, 32
    image = Image.new('RGB', (2*w, h+header+footer), stage.panel)
    draw = ImageDraw.Draw(image)
    draw.rectangle((0, 0, 2*w, header-1), fill=stage.band)
    draw.text((16, 8), f"Veilhound  /  {clip['name']}", font=preview_font(25, True), fill=stage.ink)
    draw.text((18, 41), 'Young adult   ·   placeholder motion', font=preview_font(14), fill=stage.quiet)
    draw.text((2*w-18, 15), f"{len(frames) / clip['fps']:.2f} s   ·   {clip['fps']:g} fps",
              font=preview_font(17), fill=stage.ink, anchor='ra')
    draw.text((2*w-18, 40), 'Three cycles' if clip['loop'] else 'One-shot, played three times',
              font=preview_font(14), fill=stage.quiet, anchor='ra')
    for x, title in [(16, 'Game camera   /   45° down'), (w+16, 'Side')]:
        draw.text((x, header+h+5), title, font=preview_font(17, True), fill=stage.ink)
    ffmpeg = ['timeout', '270', 'ffmpeg', '-loglevel', 'error', '-nostdin', '-y']
    with tempfile.TemporaryDirectory(prefix='veilhound-preview-') as tmp:
        cycle = Path(tmp) / 'veilhound-cycle.mp4'
        args = ['-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', f'{2*w}x{image.height}',
                '-r', str(clip['fps']), '-i', '-', '-an', '-c:v', 'libx264', '-threads', '4',
                '-preset', 'veryfast', '-pix_fmt', 'yuv444p', '-crf', '12', str(cycle)]
        with subprocess.Popen(ffmpeg + args, stdin=subprocess.PIPE) as encoder:
            for matrices in frames:
                image.paste(stage.frame(matrices), (0, header))
                encoder.stdin.write(image.tobytes())
            encoder.stdin.close()
            if encoder.wait():
                raise RuntimeError(f"Veilhound {clip['name']} encode failed")
        subprocess.run(ffmpeg + ['-stream_loop', '2', '-i', str(cycle), '-c', 'copy',
                                 '-movflags', '+faststart', str(destination)], check=True)


def render_preview(out, clip_name):
    """Render one bounded job. Set TMPDIR to the desired scratch folder."""
    import moderngl
    out = Path(out)
    sheet = clip_name == 'sheet'
    # Explicit software EGL on Linux avoids taking a display or compute GPU.
    vendor = Path('/usr/share/glvnd/egl_vendor.d/50_mesa.json')
    if vendor.exists():
        os.environ.setdefault('__EGL_VENDOR_LIBRARY_FILENAMES', str(vendor))
    os.environ.setdefault('LIBGL_ALWAYS_SOFTWARE', '1')
    os.environ.setdefault('EGL_PLATFORM', 'surfaceless')
    os.environ.setdefault('LP_NUM_THREADS', '4')
    with moderngl.create_standalone_context(backend='egl') as ctx:
        viewport = (268, 168) if sheet else (544, 334)
        stage = PreviewStage(ctx, out / 'young' / 'rig', *viewport)
        if sheet:
            destination = out / 'veilhound-rig-sheet.png'
            preview_sheet(stage, destination)
        else:
            clip = next((c for c in stage.spec['clips'] if c['name'] == clip_name), None)
            if clip is None:
                raise ValueError(f'Veilhound rig has no clip {clip_name!r}')
            destination = out / f'veilhound-clip-{clip_name}.mp4'
            preview_video(stage, clip, destination)
        print(f"Veilhound preview {destination.name}  {ctx.info['GL_RENDERER']}", flush=True)


def compare_roundtrip(out):
    """Exercise the same import and FRIG writers used after a Blender edit."""
    with tempfile.TemporaryDirectory(prefix="veilhound-roundtrip-") as tmp:
        returned = Path(tmp)
        write_rig(returned, *read_rigged_glb(out / "veilhound-young-rigged.glb"))
        orig, (a,), x = read_rig(out / "young" / "rig")
        back, (b,), y = read_rig(returned)
        bones = [(k["name"], k["parent"]) for k in orig["bones"]]
        require(bones == [(k["name"], k["parent"]) for k in back["bones"]], "Round-trip skeleton differs")
        require(list(x) == list(y), "Round-trip clip names differ")
        for left, right in zip(orig["clips"], back["clips"]):
            require(all(left.get(k) == right.get(k) for k in ("name", "frames", "fps", "loop", "speed_mps")),
                    "Round-trip timing differs")
        require(a[0].shape == b[0].shape and a[1].shape == b[1].shape, "Round-trip mesh counts differ")
        delta = {k: float(np.max(np.abs(a[0][k].astype(float) - b[0][k]))) for k in ("p", "c", "j", "w")}
        changes = {k: float(np.max(np.abs(x[k] - y[k]))) for k in x}
        heads = np.asarray([k["head"] for k in orig["bones"]]) - np.asarray([k["head"] for k in back["bones"]])
        # Primitive order can change when the exporter partitions by material.
        def sort_tri(t):
            return t[np.lexsort(t.T[::-1])]
        require(np.array_equal(sort_tri(a[1]), sort_tri(b[1])), "Round-trip triangle topology differs")
        require(delta["j"] == delta["w"] == delta["c"] == 0 and delta["p"] <= 2e-6,
                f"Round-trip skin differs: {delta}")
        require(np.max(abs(heads)) < 2e-6 and max(changes.values()) < 2e-5, "Round-trip pose differs")
        return dict(bone_names_and_parents="identical", triangle_topology="identical", vertex_max_abs=delta,
                    joint_head_max_abs_m=float(np.max(abs(heads))), matrix_max_abs=changes,
                    tolerance=dict(head_and_vertex_m=2e-6, matrix_element=2e-5, weight_byte=0))


def verify_run(out):
    """Record Blender's imported bones/actions and the actual encoded streams."""
    report_path = out / "report.json"
    report = json.loads(report_path.read_text())
    check = """
import bpy, json, sys
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.context.scene.render.fps = 60
bpy.ops.import_scene.gltf(filepath=sys.argv[-1])
arms = [o for o in bpy.context.scene.objects if o.type == 'ARMATURE']
print('VEILHOUND_IMPORT ' + json.dumps(dict(armatures=len(arms), bones=list(arms[0].data.bones.keys()),
      actions=list(bpy.data.actions.keys()), version=bpy.app.version_string)))
"""
    imports = []
    for age in report["ages"]:
        path = out / f"veilhound-{age}-rigged.glb"
        result = subprocess.run(["blender", "-b", "--factory-startup", "-t", "2", "--python-exit-code", "1",
                                 "--python-expr", check, "--", str(path.resolve())],
                                capture_output=True, text=True, timeout=270, check=True)
        row = next(line for line in result.stdout.splitlines() if line.startswith("VEILHOUND_IMPORT "))
        data = json.loads(row.split(" ", 1)[1])
        rig = report["ages"][age]
        require(data["armatures"] == 1 and set(data["bones"]) == {b["name"] for b in rig["bones"]}
                and set(data["actions"]) == set(rig["checks"]), f"Blender import differs: {age}")
        line = f"BLENDER {path.stem} armatures=1 bones={len(data['bones'])} actions={len(data['actions'])}"
        print(line)
        imports.append(dict(age=age, raw=line, **data))
    media = {}
    for name, clip in report["ages"]["young"]["checks"].items():
        path = out / f"veilhound-clip-{name}.mp4"
        result = subprocess.check_output(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
                                          "stream=codec_name,pix_fmt,r_frame_rate,nb_frames,duration,width,height",
                                          "-of", "json", str(path)], timeout=270)
        stream = json.loads(result)["streams"][0]
        require(stream["codec_name"] == "h264" and stream["pix_fmt"] == "yuv444p" and
                stream["r_frame_rate"] == "60/1" and int(stream["nb_frames"]) == 3 * clip["frames"] and
                abs(float(stream["duration"]) - 3 * clip["duration_s"]) < 1/60 and
                b"crf=12.0" in path.read_bytes(), f"Video timing or encoding differs: {name}")
        media[name] = dict(file=path.name, crf=12, **stream)
    with Image.open(out / "veilhound-rig-sheet.png") as im:
        sheet = im.size
        im.verify()
    report.update(blender=imports, videos=media, sheet_pixels=sheet, choices=RIG_CHOICES)
    report_path.write_text(json.dumps(report, indent=2, allow_nan=False) + "\n")
    print(f"MEDIA clips={len(media)} frames={sum(int(m['nb_frames']) for m in media.values())} "
          f"rate=60/1 codec=h264 format=yuv444p crf=12 sheet={sheet[0]}x{sheet[1]}")


def cli():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--verify", action="store_true", help="check Blender imports and encoded previews in a run")
    modes.add_argument("--from-glb", action="store_true", help="convert the edited binary glTF to a FRIG1 folder")
    modes.add_argument("--preview", metavar="CLIP", help="render one named clip, or sheet, in the existing run")
    parser.add_argument("source", type=Path, help="model folder, edited GLB, or existing run for --preview")
    parser.add_argument("out", type=Path, nargs="?", help="destination run or FRIG1 folder")
    args = parser.parse_args()
    if args.verify:
        if args.out:
            parser.error("--verify takes the run folder only")
        verify_run(args.source)
        return
    if args.preview:
        if args.out:
            parser.error("--preview takes the run folder only")
        render_preview(args.source, args.preview)
        return
    if args.out is None:
        parser.error("supply the output folder")
    if args.from_glb:
        write_rig(args.out, *read_rigged_glb(args.source))
        doc, _, clips = read_rig(args.out)
        print(f"FRIG1 imported bones={len(doc['bones'])} clips={len(clips)} weights=255 matrices=finite")
        return
    args.out.mkdir(parents=True, exist_ok=True)
    # Young and old are required; the mane steps are built when the model folder holds them.
    built = [a for a in AGES if a in ("young", "old") or (args.source / f"veilhound-{a}-standing.glb").exists()]
    ages = {age: build_age(args.source, args.out, age) for age in built}
    require(all(a["bones"] == ages["young"]["bones"] for a in ages.values()), "The bind skeletons differ")
    report = dict(model=str(args.source.resolve()), ages=ages, roundtrip=compare_roundtrip(args.out),
                  fps=60, placeholder=True, choices=RIG_CHOICES)
    (args.out / "report.json").write_text(json.dumps(report, indent=2, allow_nan=False) + "\n")


RIG_CHOICES = [
    "The frozen young and old standing samples supply the albedo, materials, age and six-pad bind. "
    "Keep the source anchor and metric scale. The GLB reflects Z as the model exporter does.",
    "Skin uses the four strongest local influences per vertex. The rest lattice is exact in GLB. "
    "FRIG triangles are inset by 1/64 voxel for the engine's half-voxel surface test. "
    "Each GLB bone points its local Y toward its first child. Leaves continue their parent direction.",
    "Weight falloff is squared raised-cosine over 16 cm axial, 12 cm appendage, 3.5 cm lip, "
    "with rank cutoff tapered over 6 or 2 cm. Distal fringe blends to its growth bone over 7 cm "
    "where that attachment owns at least 65% of the local weight. Touching locks share their bend.",
    "The four lip bones part the painted closed seam. A strip of lining folds flat there at bind and "
    "unfolds with source throat and tooth colours. It approximates the open reference in frontal projection. "
    "The engine SKIN bake retains rest voxels, which limits interior detail exposed in animation.",
    "All timings, angles, amplitude, stride, duty factor, body crouch and foot swings are placeholder motion. "
    "Both ages use the same choreography. Walk alternates tripods. Run bounds hind, middle, then fore pairs.",
    "Rest and upright breathe, scan and drift. Rise/settle use staggered foot transfers. "
    "Sleep curls onto the right side, with a crouch and roll in both one-shots.",
    "Graze repeats the coarse 1.8-second two-tear feed and swallow. Howl holds a lifted head. "
    "Display spreads the forelimbs at the supplied upright angles.",
    "Grounding is a shared vertical translation per frame, measured on the actual skinned surface. "
    "Neighbour extensions are centre distances over one voxel edge at every differently owned adjacent pair. "
    "Units are metres. A null paw contact denotes support on the flank.",
    "Baked spacing reproduces the unit-quad nearest-triangle sample and X-fast six-neighbour interior fill "
    "from fine_skin.rs. Surface spacing counts exposed/exposed neighbours. The solid includes interior "
    "voxels whose weights the engine copies from their nearest skin. Duplicate lip banks open intentionally.",
    "Walk duty 58%, alternate tripods 1/2 cycle apart. Run duty 41%, hind/middle/front phase "
    "0/.19/.40 cycles and each right foot offset .025. An IK solve keeps the stance pads planted. "
    "The 1.5 s transitions include the endpoint key, giving 91 stored frames at 60 Hz.",
    "The sheet and videos present young at 38 degrees yaw/45 degrees elevation and in profile. "
    "Each film plays three times at 60 fps at 1088x432, with neutral directional fill, quarter-metre grid, "
    "four-sample antialiasing and clip-local framing. The artist can replace every motion.",
]


if __name__ == "__main__":
    cli()
