# Colony building and marker models (BUILD-MODELS, round 1, 2026-11-26)

Voxel model **candidates** for what the colony builds: store, workbench, hunter's rack,
latrine, beacon and the designation markers (dig, fell, gather). Three designs each. None
is picked; the look is Wrysk's (`design/colony.md`, "Buildings and materials"; "Buildings and designations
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

## Round 2 (BUILD-MODELS-2, 2026-11-26): fine models with levels, in three makes

Round 1 picked nothing. Wrysk: "we could do higher fidelity and LoD, the way we started for the
frondgrazers", and "we might use various models depending on material it was built with"
(`design/colony.md`, "Buildings and materials"). Round 2 is the same subjects as **fine voxel models with a level
chain**, each building in three makes (ship tech, wood, stone), plus the beacon and the marker
families. Still candidates: none is picked, every colour and size is an option.

- `finelib.py`: the fine grid, the palette (material name, sRGB, glows), the drawing helpers
  (boxes, chamfered boxes, cylinders, poles, planks, dry-stone, wattle) and the `.fvx` writer.
- `designs_r2.py`: every model, one function each, with its idea, what it assumes and its
  round 1 parent. `BUILDINGS` lays out the sheets (rows of makes).
- `build_r2.py OUT [NAME ...]`: writes `OUT/<name>.fvx`, `palette.json`, `models.json`, `info.json`.
- `shots_r2.py MODELS SHOTS [GROUP ...]`: the capture's shot list (panels, close, lod, camps, film).
- `sheets_r2.py MODELS CAPTURE OUT`: the labelled sheets.
- `run_r2.sh [GROUP ...]`: all of the above, the capture and the `.glb` export.
- `crates/cubarium/examples/build_models_r2_capture.rs`: draws the shot list headless through
  the render core's fine pass. `crates/cubarium/examples/fine_voxel_export.rs`: a model's finest
  level as `.glb`.

Fidelity: the fine voxel is the world's 0.125 m cell / 16 = 7.8125 mm, the fine bloomcrown's
and the fine colonist's (the fine frondgrazer's is 125 / 32 = 3.9 mm). A level's box is at most
256 voxels an axis (`cubarium_gpu::fine::MAX_DIM`), so 7.8 mm allows 2.0 m an axis and 3.9 mm only
1.0 m, less than most of these. The chain is 5 levels (7.8, 15.6, 31.25, 62.5, 125 mm) made by
the fine path's own downsampling and ball rule; the last is on the world's grid.

The file is the fine path's FVX1 unchanged, static (kind 0, no bones). Its material names are
`finelib.PALETTE`'s; a building's colours are in `palette.json` beside it, not in a species coat.

Frame: as round 1 (the anchor is the low corner of the air cell over the origin face, +y up, the
front faces -z). Coordinates in `designs_r2.py` are fine voxels; `C` = 16 is one world cell.

Two rules of the chain that the designs follow (`cubarium_gpu::fine::Grid::downsample`): a
coarser voxel takes the colour covering most of its eight children, level by level, and a tie
goes to the material listed first in the file. So a colour meant to lead must lead in small
blocks too (thin dark lines, never dark patches), or the coarse levels drift to the wrong tone.

Rebuild and draw everything (headless; GPU on the RTX 5090; about half a minute):

```sh
cargo build --release -p cubarium --example build_models_r2_capture --example fine_voxel_export
art/buildings/run_r2.sh panels close lod camps film   # writes to art/gen/runs/build-models-r2-2026-11-26
```

To edit one model, change its function in `designs_r2.py` (or a colour in `finelib.PALETTE`) and
rerun the line above; `python3 art/buildings/build_r2.py OUT NAME` rebuilds one file alone.

## Round 2 in the world (MODELS-WORLD, 2026-11-27)

The app draws built stores, workbenches, hunter's racks, latrines and delivered beacons as these
fine models, in the render core's fine pass (no pick: the defaults are working values).

- **Make the files:** `scripts/make-building-models.sh` (about 5 s; `--force` remakes them). It runs
  `build_r2.py` into `art/gen/runs/building-models/models/` (generated, never committed) when a file
  is missing or a source is newer. `scripts/build-godot-ext.sh` and `scripts/run-game.sh` run it.
- **Pick a candidate:** `[render.buildings]` in `config/desktop/terrarium.toml` (`store`,
  `workbench`, `rack`, `latrine`, `beacon`; `models_dir`; `ease_s`, the appear and switch fade), or
  live in the dev menu (backquote): "Building models", one row per subject, click to step.
- A missing file is logged once and leaves that building on today's picture. The rack's and the
  latrine's timber cells stay in the world (and its shadow) but are left out of the meshes.
- Pictures: `art/gen/runs/models-world-2026-11-27/` (sheets per make, `switch-zoom.mp4`, cost).
