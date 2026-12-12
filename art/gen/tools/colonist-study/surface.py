"""Use the game's skin regions and five-tone key table on the new base and its worn pieces."""
import json
import numpy as np

import portraits
import colour
import skin


def display(labels, colours, doc, which):
    """Replace only SKIN1 tint keys with the selected tone, then coalesce duplicates."""
    start = len(colours)-len(doc['drawn'])
    assert list(colours[start:]) == doc['drawn']
    visible = list(colours[:start]) + doc['tones'][which]['colours']
    table, slots = np.unique(visible, return_inverse=True)
    return np.r_[0,slots+1][labels], list(table)


def finish(person, grid, bones, palette, *, keys):
    """Paint just the exposed skin, preserving facial marks and untouched clothing colours.

    Blender sees the chosen tone. The game's rig carries a distinct palette key for
    each set of five colours, even if two would coincide in the chosen Blender tone.
    """
    pal = json.loads((portraits.BASE / 'skin-palette.json').read_text())
    tones = [t['hex'] for t in pal['tones']]
    which = tones.index(palette[0])
    # Use the game's common reference tone for the key allocator, including
    # on a light or dark character. Only the final Blender colours vary by look.
    rows = person['skin']
    # Material labels 1..5 are the complexion, shade, light, cheek and lip.
    # Preserve the artist's contrast on top of the region rules in linear light.
    n = rows.shape[1]
    reference = np.array([colour.to_lin(colour.hex_srgb(c)) for c in rows[2]])
    ratio = np.ones((len(palette)+1,3), dtype='f')
    ratio[1:n+1] = reference/reference[0]
    kept = np.where(grid>n,grid-n,0)
    # The kept list includes the entire fitted outfit, if present.
    pal['clothes']['colours'] = []
    marks = (bones==4) & np.isin(grid, [5,6,7])
    heads = dict(head=bones==4, feature=marks, ratio=ratio[grid],
                 kept=kept, kept_colours=palette[n:])
    material = np.where(kept,4,np.minimum(grid,1)).astype('B')
    labels, colours, doc, counts = skin.paint(material,bones,person['lo'],
                                              list(person['names']),person['joints'],pal,heads,key_radius=5)
    assert np.array_equal(labels>0, grid>0)
    assert len(colours)<=4096
    # These bodies keep the fabric as ordinary named colours, so the generic
    # underwear key from the donor tool need not be present in the mesh.
    assert not np.any(labels==1)
    doc['kept']['colours'] = palette[n:]
    if not keys:
        labels, colours = display(labels, colours, doc, which)
    print('skin',counts['skin_voxels_seen'],'exposed cells,',len(colours),'colours,',
          counts['classes'],'skin classes',flush=True)
    return labels, colours, doc
