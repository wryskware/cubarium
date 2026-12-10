"""Stage 4: review renders of the dressed GLBs in background Blender (no window), as BODY-ART round 4's studio did.

  sh render.sh RUN NAME[:MODE] ...      (MODE views, the default, or close)
Writes RUN/renders/<name>-<view>.png: views front, side, back, three (rest pose, 532 px/m) and game (the game camera,
45 degrees down, 512 px/m); close: armpit, shoulder, crotch (rest pose), stride-side and stride-three (the walk clip's
frame with the legs furthest apart). Cycles on the CPU.
"""
import json, math, os, sys
import bpy
from mathutils import Matrix, Vector

argv = sys.argv[sys.argv.index('--') + 1:]
RUN = argv[0]
OUT = os.path.join(RUN, 'renders')
SC = bpy.context.scene


def srgb(c):
    return [((n / 255 + .055) / 1.055) ** 2.4 if n > 10 else n / 255 / 12.92 for n in bytes.fromhex(c)]


def setup():
    global SC
    bpy.ops.wm.read_factory_settings(use_empty=True)
    SC = bpy.context.scene
    SC.render.fps = 30
    SC.render.engine = 'CYCLES'; SC.cycles.device = 'CPU'; SC.cycles.samples = 48
    SC.cycles.max_bounces = 2; SC.cycles.diffuse_bounces = 1; SC.cycles.use_denoising = True
    SC.render.threads_mode = 'FIXED'; SC.render.threads = 6
    SC.render.film_transparent = True
    SC.render.image_settings.file_format = 'PNG'; SC.render.image_settings.color_mode = 'RGBA'
    SC.view_settings.view_transform = 'AgX'; SC.view_settings.look = 'None'; SC.view_settings.exposure = .12
    w = bpy.data.worlds.new('Soft daylight'); w.use_nodes = True
    w.node_tree.nodes['Background'].inputs[0].default_value = (1, 1, 1, 1)
    w.node_tree.nodes['Background'].inputs[1].default_value = .80; SC.world = w
    cam = bpy.data.objects.new('Review camera', bpy.data.cameras.new('Orthographic'))
    SC.collection.objects.link(cam); cam.data.type = 'ORTHO'; SC.camera = cam
    for name, energy, size in [('Key', 48, 2.15), ('Fill', 14, 2.6)]:
        lamp = bpy.data.lights.new(name, 'AREA'); lamp.energy = energy; lamp.shape = 'DISK'; lamp.size = size
        SC.collection.objects.link(bpy.data.objects.new(name, lamp))


def camera(turn, elev, w, h, ppm, cz=.50, cy=0.0):
    yaw, e = math.radians(turn), math.radians(elev)
    toward = Vector((math.sin(yaw) * math.cos(e), -math.cos(yaw) * math.cos(e), math.sin(e)))
    right = Vector((math.cos(yaw), math.sin(yaw), 0))
    up = toward.cross(right)
    rot = Matrix((right, up, toward)).transposed().to_4x4()
    centre = Vector((0, cy, cz)); cam = SC.camera
    cam.matrix_world = Matrix.Translation(centre + toward * 4) @ rot
    cam.data.ortho_scale = max(w, h) / ppm
    SC.render.resolution_x = w; SC.render.resolution_y = h
    for name, offset in [('Key', -1.45 * right + 1.6 * up + 1.5 * toward), ('Fill', 1.5 * right + .75 * up + 1.3 * toward)]:
        lamp = bpy.data.objects[name]; lamp.location = centre + offset
        lamp.rotation_euler = (-offset).to_track_quat('-Z', 'Y').to_euler()


def figure(name):
    bpy.ops.import_scene.gltf(filepath=os.path.join(RUN, 'glb', name + '.glb'))
    arm = next(o for o in SC.objects if o.type == 'ARMATURE')
    mesh = next(o for o in SC.objects if o.type == 'MESH')
    for slot in mesh.material_slots:
        m = slot.material
        c = m.get('srgb')
        m.use_nodes = True
        bs = next(n for n in m.node_tree.nodes if n.type == 'BSDF_PRINCIPLED')
        for l in list(bs.inputs['Base Color'].links):
            m.node_tree.links.remove(l)
        bs.inputs['Base Color'].default_value = srgb(c) + [1]
        bs.inputs['Roughness'].default_value = .92
        bs.inputs['Specular IOR Level'].default_value = .09
        # A colour-matched ambient fill softens self-shadow on voxel stairs (round 4's review plates).
        bs.inputs['Emission Color'].default_value = srgb(c) + [1]
        bs.inputs['Emission Strength'].default_value = .33
    return arm


def clip(arm, action):
    ad = arm.animation_data
    tracks = list(ad.nla_tracks)
    tr = next(t for t in tracks if t.name.lower().startswith(action))
    st = tr.strips[0]
    for t in tracks:
        t.mute = True
    ad.action = st.action
    if hasattr(st, 'action_slot') and st.action_slot:
        ad.action_slot = st.action_slot
    first = st.action.frame_range[0]
    SC.frame_set(int(first))
    return first


def shot(name):
    SC.render.filepath = os.path.join(OUT, name + '.png')
    bpy.ops.render.render(write_still=True)


def still(name, mode, spots):
    setup()
    arm = figure(name)
    first = clip(arm, 'rest')
    if mode == 'views':
        for nm, turn, elev in [('front', 90, 0), ('side', 0, 0), ('back', -90, 0), ('three', 46, 10)]:
            camera(turn, elev, 360, 580, 532, .5)
            shot(f'{name}-{nm}')
        camera(38, 45, 494, 510, 512, .485)
        shot(f'{name}-game')
    elif mode == 'close':
        s = spots
        # The wearer's right armpit from in front, to his right and a little below; both shoulders from behind and above.
        camera(70, -10, 480, 460, 1400, s['armpit'], -s['armpit_side'])
        shot(f'{name}-armpit')
        camera(-40, 22, 720, 520, 1200, s['shoulder'])
        shot(f'{name}-shoulder')
        camera(90, -4, 480, 420, 1400, s['crotch'])
        shot(f'{name}-crotch')
        first = clip(arm, 'walk')
        SC.frame_set(int(first))
        camera(0, 4, 560, 640, 900, .33)
        shot(f'{name}-stride-side')
        camera(30, 12, 560, 640, 900, .33)
        shot(f'{name}-stride-three')


def spots(name):
    import numpy as np
    d = np.load(os.path.join(RUN, 'bodies', name.rsplit('-', 1)[0] + '.npz'))
    lm = dict(zip(['ground', 'ankle', 'knee', 'crotch', 'hip', 'waist', 'shoulder', 'neck'], d['landmarks'].tolist()))
    J = dict(zip(d['names'].tolist(), d['J'].tolist()))
    return dict(armpit=(lm['shoulder'] - 24) / 256, armpit_side=(abs(J['arm.upper.R'][2]) - 4) / 256,
                shoulder=(lm['shoulder'] - 4) / 256, crotch=(lm['crotch'] - 6) / 256)


still(argv[1], argv[2], spots(argv[1]))
sys.stdout.flush()
os._exit(0)
