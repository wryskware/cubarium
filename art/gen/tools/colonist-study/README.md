# Compact colonist models

The adult colonists use the compact B frame. Each body starts with one continuous surface from
the neck over the shoulder to the arm. Its proportions, fingers and stance are defined before
the head, hair or clothing is fitted. The height with hair is 256 fine cells, or one metre.
The reference sheets live under `art/gen/runs/colonist-look-2026-12-07/r4/` and
`art/gen/runs/colonist-look-2026-10-22/r3/`. Wrysk's picks are in
`design/art-direction/standing-picks.md` under “Colonists”.

## Make the models

From the checkout root, use a scratch folder of your own. Submit each command through labd and
let it finish successfully before starting a job that reads its output.

```sh
tool=art/gen/tools/colonist-study
out=/build/scratch/colonist-fitting
colonist_job() {
    lab quick --name colonist-models --threads 1 --mem-gb 3 -- env UV_OFFLINE=1 OPENBLAS_NUM_THREADS=1 \
        uv run --no-project --with scipy --with numpy --with pillow python -B "$tool/$1" "${@:2}"
}
colonist_job models.py "$out" --field
colonist_job cast.py "$out"
colonist_job catalog.py "$out/colonists.html"
```

* `base/B-{man,woman}.glb` show the Cartographer and Botanist in base layers. Their NPZ files
  contain the editable assemblies. `kit/` holds their dressed GLBs. `samples/` has further fits.
  Each exports the same 23 named joints, a rest pose and a walk with planted feet at 1 m/s.
* Open `colonists.html` locally in a WebGL 2 browser. Rotate, zoom, play or scrub the walk.
  All choices work on either body. Button is the default nose and Bridge remains selectable.
  Save choices writes JSON. Export GLB writes the assembled surface with selectable material slots
  and both clips. The viewer uses a simplified skin palette and 11-bit weights. The Python exporter
  adds regional skin shading and variation.
* Load or `--recipe` can reopen a selection from JSON or from a compact sculpted GLB made by these
  tools. The GLB stores the choices under `extras.selection`. Reopening rebuilds the parts, including
  any skin hidden by the outfit. External edits to a mesh in Blender stay in that mesh. They are
  outside the saved choices.
* For body or head changes, use a fresh output folder so the original fitting stays available.
  A saved selection supplies the build and whether to wear the kit. The CLI uses tones 1 to 5.
  JSON uses zero-based tone indices. Goggles fit over the selected hairstyle with the field kit.
  The following are independent examples.

```sh
colonist_job models.py "$out/from-page" --recipe /path/to/choices.json
colonist_job models.py "$out/change" --recipe "$out/kit/B-man.glb" --style crop --no-goggles
colonist_job models.py "$out/swap" --from-base "$out/base/B-woman.npz" --look Archivist --nose bridge
colonist_job models.py "$out/custom" --builds man --style forelock --beard trim --tone 4 --freckles --field
```

In the NPZ, `template` and `template_bones` are the complete headless body. The fitted `base`,
`face`, `hair`, `beard` and `glasses` share forward, up, left coordinates. Zero is empty. The
other values are one-based palette indices. Remount a new look from the template to recover
cells hidden by the previous look. The field kit is generated separately over the untouched
body. Head parts bind rigidly wherever they touch a surface corner. The rest of the neck and
garments are weighted from the headless fitting. The pack never carves into a shoulder.

## Check and install

To reproduce the approved game pair in a fresh folder, run the complete build from the checkout root.
This example writes the ten files to a scratch copy. Drop the last argument to install in the game.

```sh
run=/build/scratch/colonist-rebuild
lab quick --name colonist-body --threads 1 --mem-gb 3 -- \
  sh art/gen/tools/colonist-body/rebuild.sh "$run" "$run/copy"
```

For the workshop models made above, check the actual selections.

```sh
colonist_job check_parts.py "$out"
colonist_job check_walk.py "$out" --page "$out/colonists.html"
colonist_job install.py "$out"
```

These check the shoulder contour, hairline coverage, goggles, head attachments, saved choices,
exported joints, foot plant, viewer motion and skin weights. The walk check tests the moving
triangles for intersections at the hands, coat hem and lower legs. The installer checks both
game rigs and their five-tone SKIN1 tables. The last command validates without copying. With `--dress` it also regenerates the
standard field kit from the two saved base grids, including goggles for the swept hair.
Leave off `--dress` to preserve a custom fit. To install a chosen pair, pass
`--dest assets/fine-rigs/colonist` to `install.py`. Only the five named files per body are copied
from `kit/B/`. The app reads the tracked assets directly. There is no runtime dependency on the
workshop or on the offline viewer.

To see the actual GLBs at rest and in motion, render them with Blender on a labd CPU job.

```sh
lab quick --name colonist-turns --threads 4 --mem-gb 5 -- sh "$tool/turns.sh" "$out/turns" \
    front,three,side,back,stride,passing,face,turn,profile "$out"/base/*.glb
```

## Earlier proportion studies

Workshop candidates for the adult colonists. Each silhouette starts from cross sections in fine cells.
The torso, arms, hands, legs and feet blend before the head and hair are added. No pack or garment
controls a body measurement. All three frames share the same 256-cell height with hair.

From the checkout root, run the CPU job

```sh
lab quick --name colonist-form --threads 1 --mem-gb 3 -- sh art/gen/tools/colonist-study/run.sh runs/colonist-form --glb
```

Omit `--glb` for just the grids and previews. See `lineup.png` for the proportion choice and
`three-frames.png` for the turns. The images use orthographic views of the bind grids with soft
lighting. The GLBs use the existing rest and walk clips, which adjust arm position.

The NPZ grids use forward, up, left axes. Within a frame, swap the hair array between builds
and give occupied hair cells bone 4. Hair covers face paint, which covers the base. Zero is empty,
other values are one-based palette indices. Base layers are painted on. The face is a shared
placeholder. The hands have a thumb and grouped fingers.

The earlier check covers connected volumes, mirror symmetry before hair, hair exchange,
shoulder contours and GLB indices, weights and animation values. Use the compact model
commands above for the final hands, faces, clothing and animation.

## Cartographer comparison

After generating the grids, compare A and B in the same field kit with this CPU job.

```sh
lab quick --name field-coat --threads 1 --mem-gb 3 -- env UV_OFFLINE=1 OPENBLAS_NUM_THREADS=1 uv run --no-project --with scipy --with numpy --with pillow python -B art/gen/tools/colonist-study/field.py runs/colonist-form
```

The round-four cartographer front concept guides the coat, scarf, goggles and travel gear.
The removable outfit grid is composed in memory for `cartographer.png`. The inset shows the
same model at 96 pixels tall. This is a static fit study. The GLBs still contain the base bodies.

## Offscreen fittings

`wear.py` takes the grid folder and a fresh scratch folder. It makes four *dressed* GLBs
and a pair of FRIG1 rigs for each frame. The same code that fits the garment colours assigns
bones as the pieces are stacked. The heads, packs and hems have rigid weights. The body tool
blends the remaining joints. The exposed skin uses the five existing base tones, without the
live bodies' regional shading. A rigid-cell check samples hand and forearm clearance at rest
and at twelve phases of the walk before export.

```sh
lab quick --name field-rigs --threads 1 --mem-gb 3 -- env UV_OFFLINE=1 OPENBLAS_NUM_THREADS=1 uv run --no-project --with scipy --with numpy --with pillow python -B art/gen/tools/colonist-study/wear.py runs/colonist-form /build/scratch/colonist-field/kit
/build/cubarium-tools/cargo-slot.sh cargo build --release -p cubarium --features rtx --example colonist_body_capture
```

For a portable labd GPU job, stage the capture executable and the exported `kit/A` and
`kit/B` directories as three inputs. The following goes inside the capture script.

```sh
"$LAB_FILES/colonist_body_capture" field "$LAB_OUT/cap" --root "$PWD" --config config/desktop/terrarium-512.toml --size 512x128x512 --kit "$LAB_FILES" --motion
```

Omit `--kit "$LAB_FILES"` to load the installed pair under `assets/` directly. In that mode
the shots go in `cap/installed/`. Omit `--motion` for stills only. The scene uses the app
renderer and a founded seed 53 world.
The two people and a frondgrazer are staged for comparison, with the person IDs chosen for
matching tones. For the motion check the pair walk toward a tracking camera. The main images
use four samples at 100%. Only the short flicker check uses smooth mode at 50%.
Run `review.py CAPTURE_DIR OUTPUT_DIR` in a CPU job with Pillow and ffmpeg to put A and B
side by side at native resolution. The comparison jobs leave the game assets alone.
