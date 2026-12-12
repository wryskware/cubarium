"""Make an editable base and a moving GLB with selected face and hair parts."""
import argparse
from dataclasses import asdict, replace
import json
from pathlib import Path
import struct

import numpy as np
from scipy import ndimage as ndi

import portraits
import study
import wear
import surface
from weights import fitted


BUILDS = ('man', 'woman')
CHOICES = {
    'jaw': ('square','oval','broad'),
    'nose': ('button','bridge'),
    'style': ('sweep','gathered','kerchief','plait','waves','curls','coils','forelock',
              'crest','crop','bob','twists','bare'),
    'colour': tuple(portraits.HAIR),
    'expression': ('bright','steady','calm','wry'),
    'beard': ('none','trim','full'),
}


def recipe(path):
    """Validate a saved workshop selection before constructing any path or geometry."""
    if path.suffix.lower() == '.glb':
        # Only the embedded choices are input. Ignore the buffers, materials and mesh.
        with path.open('rb') as source:
            header = source.read(20)
            if len(header) != 20:
                raise ValueError('Missing GLB header')
            magic, version, size, length, chunk = struct.unpack('<4sIII4s', header)
            if ((magic, version, chunk) != (b'glTF', 2, b'JSON') or size != path.stat().st_size
                    or length > min(size-20, 4*1024*1024)):
                raise ValueError('Invalid workshop GLB header')
            doc = json.loads(source.read(length))
        extras = doc.get('extras') if isinstance(doc, dict) else None
        obj = extras.get('selection') if isinstance(extras, dict) else None
    else:
        obj = json.loads(path.read_text())
    if (not isinstance(obj, dict) or obj.keys() != {'format','build','field','goggles','look'}
            or obj['format'] != 'Cubarium B' or obj['build'] not in BUILDS
            or type(obj['field']) is not bool or type(obj['goggles']) is not bool
            or (obj['goggles'] and not obj['field'])):
        raise ValueError('Expected a Cubarium B workshop selection')
    parts = obj['look']
    if isinstance(parts,dict):
        parts.setdefault('freckles',False)
    if (not isinstance(parts, dict) or parts.keys() != portraits.Look.__annotations__.keys()
            or type(parts['tone']) is not int or not 0 <= parts['tone'] < len(portraits.TONES)
            or type(parts['spectacles']) is not bool or type(parts['freckles']) is not bool
            or parts['carved'] is not True):
        raise ValueError('Incomplete or invalid face selection')
    for key, choices in CHOICES.items():
        if parts[key] not in choices:
            raise ValueError(f'Invalid selection for {key}')
    return obj['build'], portraits.Look(**parts), obj['field'], obj['goggles']


def source(path):
    """Restore the untouched neck as well as the covered skin before swapping a part."""
    with np.load(path, allow_pickle=False) as saved:
        assert list(saved['names']) == study.rig.NAMES and np.array_equal(saved['lo'], study.LO)
        body = saved['template'], saved['template_bones'], saved['joints']
        look = portraits.Look(**json.loads(saved['look'].item()))
        return saved['frame'].item(), saved['build'].item(), look, body


def make(frame, build, look, body=None):
    if body is None:
        body = study.sculpt_body(build == 'woman', frame)
    head = portraits.Head(study.HEAD_SCALES[frame])
    person = portraits.assemble(body, head, look)
    person['look'] = np.array(json.dumps(asdict(look)))
    grid = portraits.combined(person)
    assert ndi.label(grid>0)[1] == 1, (frame, build, look)
    assert np.array_equal(grid==0, person['bone']==255)
    assert np.all(grid <= len(person['palette']))
    for i in (21, 22):
        cell = tuple(np.floor(person['joints'][i]).astype(int) - person['lo'])
        assert person['bone'][cell] == 7+(i-21)*6
    return person


def save_base(out, frame, build, look, person, stem=None):
    name = out / (stem or f'{frame}-{build}')
    out.mkdir(exist_ok=True, parents=True)
    np.savez_compressed(name.with_suffix('.npz'), **person, frame=frame, build=build)
    study.rig.J[:] = person['joints']
    study.rig.hang = study.HANG[build]
    grid = portraits.combined(person)
    label, palette, _ = surface.finish(person, grid, person['bone'], person['palette'].tolist(), keys=False)
    study.write_glb(name.with_suffix('.glb'), label, person['bone'], person['lo'],
                    palette, whole=person['bone']==4, refine=fitted(person['joints'],person['lo']),
                    smooth_from=person['template_bones'],
                    selection=wear.workshop_choices(person, frame, build))
    print(name, look, 'occupied cells', np.count_nonzero(grid), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('out', type=Path)
    parser.add_argument('--frames', help='B for the compact frame, AB for comparison')
    parser.add_argument('--builds', nargs='+', choices=BUILDS)
    origin = parser.add_mutually_exclusive_group()
    origin.add_argument('--from-base', type=Path, help='Keep the body and rig in a saved NPZ')
    origin.add_argument('--recipe', type=Path, help='Load choices from a workshop JSON or GLB file')
    parser.add_argument('--look', choices=list(portraits.EXAMPLES))
    for key, options in CHOICES.items():
        parser.add_argument('--'+key, choices=options)
    parser.add_argument('--tone', type=int, choices=range(1,len(portraits.TONES)+1))
    relief = parser.add_mutually_exclusive_group()
    relief.add_argument('--painted', action='store_false', dest='carved', default=None)
    relief.add_argument('--sculpted', action='store_true', dest='carved', default=None)
    parser.add_argument('--field', action=argparse.BooleanOptionalAction, help='Also make the dressed GLB and game rig')
    parser.add_argument('--goggles', action=argparse.BooleanOptionalAction)
    parser.add_argument('--spectacles', action=argparse.BooleanOptionalAction)
    parser.add_argument('--freckles', action=argparse.BooleanOptionalAction)
    args = parser.parse_args()
    swaps = {k: v for k,v in vars(args).items() if k in portraits.Look.__annotations__ and v is not None}
    if 'tone' in swaps:
        swaps['tone'] -= 1
    if (args.from_base or args.recipe) and (args.frames or args.builds):
        parser.error('The saved selection supplies its frame and build')
    if args.recipe:
        try:
            build, saved, outfit, goggles = recipe(args.recipe)
        except (OSError, ValueError) as exc:
            parser.error(str(exc))
        if args.field is None:
            args.field = outfit
        if args.goggles is None:
            args.goggles = goggles and args.field
        choices = [('B', build, saved, None)]
    elif args.from_base:
        choices = [source(args.from_base)]
    else:
        choices = [(frame, build, None, None) for frame in args.frames or 'B'
                   for build in args.builds or BUILDS]
    if args.goggles and not args.field:
        parser.error('Goggles are part of the field kit. Use --field to export it.')
    for frame, build, saved, body in choices:
        if frame not in study.HEAD_SCALES:
            parser.error(f'Unknown frame {frame}')
        default = 'Cartographer' if build == 'man' else 'Botanist'
        initial = portraits.EXAMPLES[args.look] if args.look else saved or portraits.EXAMPLES[default]
        look = replace(initial, **swaps)
        person = make(frame, build, look, body)
        save_base(args.out / 'base', frame, build, look, person)
        if args.field:
            goggles = look.style == 'sweep' if args.goggles is None else args.goggles
            wear.write_fitting(person, args.out / 'kit', frame, build, goggles)


if __name__ == '__main__':
    main()
