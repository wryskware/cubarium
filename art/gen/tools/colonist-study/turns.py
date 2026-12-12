"""CPU inspection of the exported GLBs in Blender, called by turns.sh."""
import math
from pathlib import Path
import sys

import bpy
from mathutils import Matrix, Vector


def model(path, walk):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    sc = bpy.context.scene
    sc.render.fps = 30
    sc.render.engine = 'CYCLES'
    sc.cycles.device = 'CPU'
    sc.cycles.samples = 16
    sc.cycles.max_bounces = 2
    sc.cycles.diffuse_bounces = 1
    sc.cycles.use_denoising = True
    sc.render.threads_mode = 'FIXED'
    sc.render.threads = 4
    sc.render.film_transparent = True
    sc.render.image_settings.file_format = 'PNG'
    sc.render.image_settings.color_mode = 'RGBA'
    sc.view_settings.view_transform = 'Standard'
    sc.view_settings.look = 'None'
    world = bpy.data.worlds.new('Sky')
    if not world.node_tree:
        world.use_nodes = True
    world.node_tree.nodes['Background'].inputs[0].default_value = (.72, .81, 1., 1.)
    world.node_tree.nodes['Background'].inputs[1].default_value = .46
    sc.world = world
    cam = bpy.data.objects.new('View', bpy.data.cameras.new('Turnaround'))
    cam.data.type = 'ORTHO'
    sc.collection.objects.link(cam)
    sc.camera = cam
    bpy.ops.import_scene.gltf(filepath=str(path))
    mesh = next(o for o in sc.objects if o.type=='MESH')
    for slot in mesh.material_slots:
        mat = slot.material
        bs = next(n for n in mat.node_tree.nodes if n.type == 'BSDF_PRINCIPLED')
        bs.inputs['Roughness'].default_value = .96
        bs.inputs['Specular IOR Level'].default_value = .08
        # A low diffuse fill preserves local colour in deep voxel corners.
        link = bs.inputs['Base Color'].links[0].from_socket
        mat.node_tree.links.new(link, bs.inputs['Emission Color'])
        bs.inputs['Emission Strength'].default_value = .2
    arm = next(o for o in sc.objects if o.type=='ARMATURE')
    animation = arm.animation_data
    action = 'walk' if walk else 'rest'
    clip = next(t for t in animation.nla_tracks if t.name.lower().startswith(action)).strips[0]
    for track in animation.nla_tracks:
        track.mute = True
    animation.action = clip.action
    if hasattr(clip, 'action_slot') and clip.action_slot:
        animation.action_slot = clip.action_slot
    sc.frame_set(int(clip.action.frame_range[0]))
    sc.frame_start = sc.frame_current
    return sc


def pose(sc, path, yaw, pitch, width, height, ppm, focus, across=0):
    a, e = map(math.radians, (yaw, pitch))
    to_eye = Vector((math.cos(a)*math.cos(e), math.sin(a)*math.cos(e), math.sin(e)))
    right = Vector((-math.sin(a),math.cos(a),0))
    up = to_eye.cross(right)
    focus = Vector((0,across,focus))
    sc.camera.matrix_world = Matrix.Translation(focus+3*to_eye) @ Matrix((right,up,to_eye)).transposed().to_4x4()
    sc.camera.data.ortho_scale = max(width,height)/ppm
    sc.render.resolution_x = width
    sc.render.resolution_y = height
    sc.render.resolution_percentage = 100
    lights = [
        ('Sun', -1.2*right+1.65*up+1.24*to_eye, (1.,.88,.74), 53, 1.6),
        ('Bounce', 1.28*right+.4*up+1.3*to_eye, (.87,.93,1.), 10, 1.9),
        ('Edge', .87*right+1.33*up-1.04*to_eye, (1.,.84,.74), 39, 1.25)]
    for name, offset, colour, energy, size in lights:
        obj = sc.objects.get(name)
        if not obj:
            lamp = bpy.data.lights.new(name, 'AREA')
            lamp.energy, lamp.shape, lamp.size, lamp.color = energy, 'DISK', size, colour
            obj = bpy.data.objects.new(name, lamp)
            sc.collection.objects.link(obj)
        obj.location = focus+offset
        obj.rotation_euler = (-offset).to_track_quat('-Z','Y').to_euler()
    sc.render.filepath = str(path)
    bpy.ops.render.render(write_still=True)


SHOTS = {
    'front': (0,0,348,704,672,.5),
    'side': (90,0,348,704,672,.5),
    'back': (180,0,348,704,672,.5),
    'three': (-36,9,348,704,672,.5),
    'stride': (64,8,420,704,672,.5),
    'stride-back': (152,6,420,704,672,.5),
    'stride-front': (21,5,420,704,672,.5),
    'stride-side': (95,3,420,704,672,.5),
    'passing': (48,4,420,704,672,.5),
    'hand': (100,12,300,300,1930,.384,.18),
    'yoke': (146,18,660,320,1270,.69),
    'face': (0,2,396,368,1110,.845),
    'turn': (44,10,396,368,1110,.845),
    'profile': (85,2,396,368,1110,.845),
}


if __name__ == '__main__':
    target, shots, *paths = sys.argv[sys.argv.index('--')+1:]
    dest = Path(target).resolve()
    dest.mkdir(exist_ok=True, parents=True)
    for name in paths:
        file = Path(name).resolve()
        scene = None
        for view in shots.split(','):
            walk = view.startswith('stride') or view=='passing'
            if scene is None or walk != walking:
                walking = walk
                scene = model(file, walking)
            scene.frame_set(scene.frame_start + (5 if view=='passing' else 0))
            pose(scene, dest / f'{file.stem}-{view}.png', *SHOTS[view])
