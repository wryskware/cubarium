"""Dress the two editable base files in a selection of interchangeable heads."""
from dataclasses import replace
from pathlib import Path
import sys

import numpy as np

from check import check_glb
from models import make, save_base, source
from portraits import EXAMPLES


CAST = {'Tinkerer': 'woman', 'Archivist': 'woman', 'Surveyor': 'man', 'Traveller': 'man',
        'Redsun': 'woman', 'Lichenologist': 'man', 'Apprentice': 'man', 'Steward': 'man',
        'Tender': 'woman', 'Naturalist': 'woman'}


def samples(folder):
    out = folder/'samples'
    for name, build in CAST.items():
        frame, current, original, template = source(folder/'base'/f'B-{build}.npz')
        assert build == current
        look = replace(EXAMPLES[name], carved=original.carved)
        person = make(frame, build, look, template)
        slug = name.lower()
        save_base(out, frame, build, look, person, slug)
        check_glb(out / f'{slug}.glb', person['names'])
        _, _, _, body = source(out / f'{slug}.npz')
        restored = make(frame, build, original, body)
        with np.load(folder/'base'/f'B-{build}.npz') as before:
            for key in restored:
                assert np.array_equal(before[key], restored[key]), (build, name, key)
        print(build,name,'round trip OK',flush=True)


if __name__ == '__main__':
    samples(Path(sys.argv[1]))
