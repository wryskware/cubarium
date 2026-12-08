"""Headless pictures of the candidate's .glb files (no window: run with `blender -b`).

    blender -b --factory-startup --python render.py -- JOBS.json

JOBS.json: a list of {glb, out, view, px_per_m, w, h, samples, filter}. Each job imports the
.glb (the same import a person does in Blender), frames it with an orthographic camera at an
exact scale, and writes a PNG with a clear background. Cycles on the CPU, a few threads.

Views (the model faces +x, glTF y up, so Blender z up): `game` the game's camera, 45 degrees
down, the animal turned three-quarter toward it; `three` three-quarter from the front, nearly
level; `side`; `front` from straight ahead; `top` straight above with the head to the right;
or a pair [turn, elevation] in degrees (turn 0 = side, 90 = front). A job's optional `centre`
(model x forward, y up, z to its side, in metres) is the point the picture is centred on,
instead of the model's middle. Glowing parts are drawn lit and shaded (matte plus a part glow),
so their form still reads.
"""

import json
import math
import os
import sys

import bpy
from mathutils import Matrix, Vector

THREADS = 10
EMIT = 0.32
VIEWS = {"side": (0, 0), "three": (40, 14), "game": (38, 45), "front": (90, 2), "rear": (-35, 20)}


def view_axes(view):
    """Camera right, up and forward in Blender's frame."""
    if view == "top":
        return Vector((1, 0, 0)), Vector((0, 1, 0)), Vector((0, 0, -1))
    yaw, elev = VIEWS[view] if isinstance(view, str) else view[:2]
    y, e = math.radians(yaw), math.radians(elev)
    f = Vector((-math.sin(y) * math.cos(e), math.cos(y) * math.cos(e), -math.sin(e)))
    if yaw == 90:
        f.y = 0.0
    r = f.cross(Vector((0, 0, 1))).normalized()
    u = r.cross(f).normalized()
    roll = math.radians(view[2]) if isinstance(view, list) and len(view) == 3 else 0
    return math.cos(roll)*r + math.sin(roll)*u, math.cos(roll)*u - math.sin(roll)*r, f


def material(name, attr, glows):
    m = bpy.data.materials.new(name)
    try:
        m.use_nodes = True
    except Exception:
        pass
    nt = m.node_tree
    nt.nodes.clear()
    a = nt.nodes.new("ShaderNodeAttribute")
    a.attribute_name = attr
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    s = nt.nodes.new("ShaderNodeBsdfDiffuse")
    nt.links.new(a.outputs["Color"], s.inputs["Color"])
    # A common studio fill keeps the dark socks and the pale belly legible on
    # vertical cube faces. The mesh and its vertex colours stay exactly as exported.
    fill = nt.nodes.new("ShaderNodeEmission")
    nt.links.new(a.outputs["Color"], fill.inputs["Color"])
    fill.inputs["Strength"].default_value = 1.0 + (EMIT if glows else 0)
    mix = nt.nodes.new("ShaderNodeMixShader")
    mix.inputs[0].default_value = .50
    nt.links.new(s.outputs[0], mix.inputs[1])
    nt.links.new(fill.outputs[0], mix.inputs[2])
    nt.links.new(mix.outputs[0], out.inputs["Surface"])
    return m


def world():
    w = bpy.data.worlds.new("sky")
    try:
        w.use_nodes = True
    except Exception:
        pass
    nt = w.node_tree
    nt.nodes.clear()
    bg = nt.nodes.new("ShaderNodeBackground")
    bg.inputs["Color"].default_value = (0.62, 0.60, 1.0, 1.0)
    bg.inputs["Strength"].default_value = 0.55
    out = nt.nodes.new("ShaderNodeOutputWorld")
    nt.links.new(bg.outputs[0], out.inputs["Surface"])
    return w


def job(j):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    sc = bpy.context.scene
    bpy.ops.import_scene.gltf(filepath=j["glb"])
    meshes = [o for o in sc.objects if o.type == "MESH"]
    assert meshes, j["glb"]
    lo, hi = Vector((1e9,) * 3), Vector((-1e9,) * 3)
    for o in meshes:
        attrs = o.data.color_attributes
        assert len(attrs), "the import brought no vertex colours"
        attr = attrs[0].name
        for slot in o.material_slots:
            glows = slot.material.name.startswith("light")
            slot.material = material(("glow " if glows else "matte ") + o.name, attr, glows)
        for c in o.bound_box:
            p = o.matrix_world @ Vector(c)
            lo = Vector(map(min, lo, p))
            hi = Vector(map(max, hi, p))
    centre = (lo + hi) / 2
    if j.get("centre"):
        x, y, z = j["centre"]
        centre = Vector((x, z, y))     # the import turns the model's y (up) into Blender's z
    r, u, f = view_axes(j["view"])
    yaw = VIEWS[j["view"]][0] if isinstance(j["view"], str) and j["view"] != "top" else None
    if isinstance(j["view"], list):
        yaw = j["view"][0]
    if yaw == 90:
        centre.y = 0.0
    cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam"))
    sc.collection.objects.link(cam)
    cam.data.type = "ORTHO"
    cam.data.ortho_scale = max(j["w"], j["h"]) / j["px_per_m"]
    cam.data.clip_start, cam.data.clip_end = 0.01, 50.0
    rot = Matrix((r, u, -f)).transposed()
    cam.matrix_world = Matrix.Translation(centre - f * 5.0) @ rot.to_4x4()
    if yaw == 90:
        assert cam.matrix_world.translation.y == 0 and f.y == 0
        print("Veilhound front camera, lateral location and direction 0 m / 0", flush=True)
    sc.camera = cam
    # a sun from the camera's upper left, toward the viewer
    sun = bpy.data.objects.new("sun", bpy.data.lights.new("sun", "SUN"))
    sc.collection.objects.link(sun)
    sun.data.energy = 2.45
    sun.data.angle = math.radians(10)
    to_light = (-0.42 * r + 0.72 * u - 0.92 * f).normalized()
    sun.rotation_euler = (-to_light).to_track_quat("-Z", "Y").to_euler()
    sc.world = world()
    sc.render.engine = "CYCLES"
    sc.cycles.device = "CPU"
    sc.cycles.samples = j.get("samples", 96)
    sc.cycles.use_denoising = False
    sc.cycles.max_bounces = 3
    if j.get("filter") == "box":
        sc.cycles.pixel_filter_type = "BOX"
    sc.render.threads_mode = "FIXED"
    sc.render.threads = THREADS
    sc.render.film_transparent = True
    sc.view_settings.view_transform = "Standard"
    sc.view_settings.look = "None"
    sc.render.resolution_x, sc.render.resolution_y = j["w"], j["h"]
    sc.render.resolution_percentage = 100
    sc.render.image_settings.file_format = "PNG"
    sc.render.image_settings.color_mode = "RGBA"
    sc.render.filepath = j["out"]
    bpy.ops.render.render(write_still=True)
    print("RENDERED", j["out"], "verts", sum(len(o.data.vertices) for o in meshes), flush=True)


def main():
    with open(sys.argv[sys.argv.index("--") + 1]) as fh:
        jobs = json.load(fh)
    for j in jobs:
        job(j)


if __name__ == "__main__":
    try:
        main()
    except Exception:
        import traceback
        traceback.print_exc()
        sys.stderr.flush()
        os._exit(2)
    # All PNG writes are synchronous. Avoid the audio driver shutdown in headless sessions.
    sys.stdout.flush()
    os._exit(0)
