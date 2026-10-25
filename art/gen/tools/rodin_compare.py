#!/usr/bin/env python3
"""Headless smooth renders of cleaned Rodin colonists (`rodin_frig.py`'s `<name>-clean.glb`:
1 m tall, standing on z = 0, facing -y), Blender workbench with the base-colour texture.

    blender -b -t 4 --python art/gen/tools/rodin_compare.py -- stills CLEAN.glb OUTDIR
        OUTDIR/front.png and OUTDIR/three-quarter.png, the rest pose
    blender -b -t 4 --python art/gen/tools/rodin_compare.py -- film CLEAN.glb OUTDIR [--fps 30]
        OUTDIR/frame-0000.png ...: idle, walk, crouch walk and throw from a 3/4 view, each
        played for SECONDS_EACH (looped clips repeat), and OUTDIR/film.json (each frame's clip)
    blender -b -t 4 --python art/gen/tools/rodin_compare.py -- feet CLEAN.glb OUTDIR
        OUTDIR/feet.png: the feet close at rest and at four walk frames (a base-removal check)

Compose the sheet and the film with `rodin_compare_sheet.py`. Never opens a window.
"""
import argparse
import json
import math
from pathlib import Path
import sys

import bpy
from mathutils import Vector

FILM = [('graze', 'idle'), ('walk', 'walk'), ('crouch_walk', 'crouch walk'), ('throw', 'throw')]
SECONDS_EACH = 3.0
CELL = (960, 1080)


def scene_for(glb):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=str(glb))
    sc = bpy.context.scene
    arm = next(o for o in sc.objects if o.type == 'ARMATURE')
    sc.render.engine = 'BLENDER_WORKBENCH'
    sc.display.shading.light = 'STUDIO'
    sc.display.shading.color_type = 'TEXTURE'
    sc.display.shading.show_shadows = True
    sc.render.film_transparent = False
    sc.world = bpy.data.worlds.new('w')
    sc.world.color = (0.16, 0.16, 0.2)
    sc.view_settings.view_transform = 'Standard'
    # A floor disc to read the feet against.
    bpy.ops.mesh.primitive_circle_add(vertices=64, radius=0.6, fill_type='NGON', location=(0, 0, 0))
    floor = bpy.context.active_object
    mat = bpy.data.materials.new('floor')
    mat.diffuse_color = (0.42, 0.42, 0.45, 1)
    floor.data.materials.append(mat)
    floor.color = (0.42, 0.42, 0.45, 1)
    cam = bpy.data.objects.new('cam', bpy.data.cameras.new('cam'))
    sc.collection.objects.link(cam)
    sc.camera = cam
    cam.data.type = 'ORTHO'
    return sc, arm, cam


def aim(cam, azimuth_deg, elevation_deg, centre, ortho):
    a, e = math.radians(azimuth_deg), math.radians(elevation_deg)
    d = 6.0
    # Azimuth 0 looks at the face (the character faces -y).
    cam.location = centre + Vector((math.sin(a) * math.cos(e) * d, -math.cos(a) * math.cos(e) * d, math.sin(e) * d))
    cam.rotation_euler = (centre - cam.location).to_track_quat('-Z', 'Y').to_euler()
    cam.data.ortho_scale = ortho


def act(arm, name):
    a = bpy.data.actions[name]
    ad = arm.animation_data or arm.animation_data_create()
    ad.action = a
    if len(a.slots):
        ad.action_slot = a.slots[0]
    return a


def frame_at(sc, frame):
    f = math.floor(frame)
    sc.frame_set(int(f), subframe=float(frame - f))


def render(sc, path):
    sc.render.filepath = str(path)
    bpy.ops.render.render(write_still=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('mode', choices=['stills', 'film', 'feet'])
    ap.add_argument('glb', type=Path)
    ap.add_argument('out', type=Path)
    ap.add_argument('--fps', type=float, default=30.0)
    a = ap.parse_args(sys.argv[sys.argv.index('--') + 1:])
    a.out.mkdir(parents=True, exist_ok=True)
    sc, arm, cam = scene_for(a.glb.resolve())
    fps = sc.render.fps / sc.render.fps_base
    sc.render.resolution_x, sc.render.resolution_y = CELL
    centre = Vector((0, 0, 0.52))
    if a.mode == 'stills':
        arm.data.pose_position = 'REST'
        for name, az in (('front', 0), ('three-quarter', 35)):
            aim(cam, az, 8, centre, 1.3)
            render(sc, a.out / f'{name}.png')
        return
    if a.mode == 'feet':
        sc.render.resolution_x, sc.render.resolution_y = (640, 400)
        aim(cam, 20, 12, Vector((0, 0, 0.1)), 0.7)
        arm.data.pose_position = 'REST'
        render(sc, a.out / 'feet-rest.png')
        arm.data.pose_position = 'POSE'
        walk = act(arm, 'walk')
        f0, f1 = walk.frame_range
        for k in range(4):
            frame_at(sc, f0 + (f1 - f0) * k / 4)
            render(sc, a.out / f'feet-walk-{k}.png')
        return
    aim(cam, 35, 8, centre, 1.3)
    arm.data.pose_position = 'POSE'
    frames = []
    for clip, label in FILM:
        action = act(arm, clip)
        f0, f1 = action.frame_range
        dur = (f1 - f0) / fps
        for k in range(round(SECONDS_EACH * a.fps)):
            t = (k / a.fps) % dur
            frames.append((clip, label, f0 + t * fps))
    for i, (clip, label, f) in enumerate(frames):
        act(arm, clip)
        frame_at(sc, f)
        render(sc, a.out / f'frame-{i:04d}.png')
    (a.out / 'film.json').write_text(json.dumps(dict(fps=a.fps, frames=[[c, l] for c, l, _ in frames])))


if __name__ == '__main__':
    main()
