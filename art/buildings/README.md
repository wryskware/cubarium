# Colony building and marker models (BUILD-MODELS, round 1, 2026-11-26)

Voxel model **candidates** for what the colony builds: store, workbench, hunter's rack,
latrine, beacon and the designation markers (dig, fell, gather). Three designs each. None
is picked; the look is Wrysk's (`design/direction.md`, Colony: "Buildings and designations
as models in the world").

- `voxlib.py`: the frame, the parts (each part maps onto a `.cvm` palette slot and carries
  its coat colour), the drawing helpers and the `.cvm` writer.
- `designs.py`: every design, one function each, with its idea and what it assumes.
- `build.py OUT`: writes `OUT/125/*.cvm` and `OUT/250/*.cvm` (CVM2, animal kind, one bin,
  one state, as the specimens are; each folder's `manifest.json` names them as specimens),
  `OUT/coats.json`, `OUT/models.tsv` and `OUT/subjects.json`.
- `sheets.py MODELS CAPTURE OUT`: the labelled sheets from the capture's panels.

Frame: one cell is 0.125 m (the desktop world's cell; a colonist is 8 cells tall). The
anchor (0, 0, 0) is the air cell over the building's origin face (the sim's
`Building::origin`, a footprint's low-x low-z corner; for the rack and the latrine the face
the colonist stands on). +y up, the front faces -z. The 0.25 m set is a 2x downsample (a
block is set if any of its cells is).

Rebuild and draw everything (headless; GPU renders on the RTX 5090):

```sh
R=art/gen/runs/build-models-2026-11-26   # gitignored, in the main checkout
python3 art/buildings/build.py $R/models
cargo build --release -p cubarium --example build_models_capture --example voxel_export
MESA_VK_DEVICE_SELECT='10de:2b85!' target/release/examples/build_models_capture \
    $R/models $R/models/coats.json $R/models/subjects.json \
    art/gen/runs/colonist-voxel-2026-10-22/botanist-16.vox $R/capture 960 720
python3 art/buildings/sheets.py $R/models $R/capture $R
target/release/examples/voxel_export --lib $R/models/125 --coats $R/models/coats.json --out $R/glb NAME...
```

To edit a design, change its function in `designs.py` (or a part's colour in `voxlib.py`
`PARTS`) and rerun the lines above.
