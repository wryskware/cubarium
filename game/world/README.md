# `game/world/`: the world view (H1, D-0005)

`WorldView` (`world_view.tscn`, `class_name WorldView`) shows the world drawn by the Rust
renderer: the render core with a locked orthographic camera for live worlds, and the fixed
voxel walk for candidates (`design/handoffs/hybrid-renderer-2026-10-07.md`).
The mesh view of package B is in `legacy/`, runnable for comparison until Wrysk has seen
this one.

## How a frame gets here

- `WorldRenderer` (Rust, `crates/cubarium-godot/src/renderer.rs`) wraps
  `cubarium::sink::gpu::voxel::hosted::Hosted`.
- **The session's loop** copies a snapshot through a `LoopHook`
  (`crates/cubarium-session/src/hook.rs`), once a loop period when the world moved.
  It does not build the view feed for the live game.
- **The pack thread** prepares packets and publishes them through a one-slot hand-over
  (`crates/cubarium/src/sink/gpu/prepared.rs`); the presenter alone owns GPU state and makes
  each version visible with its matching texels, classes and meshes.
- **A presenter thread** draws a frame when the picture would change (at most 60 a
  second): the frame clock (tick plus the fraction toward the next), the view's turn round
  the ring, the highlight. Finished frames go into a newest-wins mailbox, through shared
  GPU slots when enabled or read-back bytes on the CPU path.
- **This node** takes the newest frame each `_process`: shared GPU slots are copied into a
  `Texture2DRD` after a byte-for-byte self-check, with an `ImageTexture` for the CPU path.
  Core frames fill the view; fixed-view frames use the desktop window's fit shader
  (`present.frag`, `WindowFit`), with bars and area averaging in linear light.
- For the fixed view, `px_per_voxel = "auto"` covers the view's size as the desktop window does
  (`cover_px_per_voxel`); a config that fixes it (the wide world's 4) keeps it.

## API

| | |
|---|---|
| `attach(session)` / `detach()` | draw a live `CubariumSession`: the renderer hooks into its loop (one view per session). `detach` keeps the last frame |
| `show_view(view)` | draw a candidate: `candidate_ref(i)` (or `candidate_view(i)`) names its session and index (`source`, `candidate`), and the candidate's own world is rendered without ticking. With input off (a thumbnail), up to two stage together until their first fast picture. With `still_lighting = "refined"` (the default), exact sky shading follows and eases in; `"fast"` stops at the first picture. Its renderer is freed once the frame is `settled`. With input on (opened large) it starts at once |
| `problem() -> String` | why nothing is drawn yet: the renderer refused to start or reported an error before its first frame (the picker shows it on the card) |
| `input_enabled` | false: no pointer or pan input |
| `reset_framing()` | the whole strip in view, the ring unturned |
| `animal_hovered(id)`, `animal_clicked(id)` | `-1` for none. A press and release under 5 px of movement is a click; more is a drag |
| `set_highlight(id)`, `follow(id)`, `stop_follow()` | the renderer draws the animal leaning 40 % toward white (the mesh view's overlay); follow eases the view onto it; panning by hand stops it |
| `capture(size) -> Image` | the latest frame as framed, fitted into `size` with bars |
| `config_path` | another presentation config (set before `attach`/`show_view`) |
| `pick(point)`, `animal_screen(id)`, `screen_to_raster(p)`, `raster_to_screen(r)` | for tools and tests |

**Live camera**: starts free (perspective): right or middle drag orbits about the surface
under the press, Q/E turn, and drag, keys, stick, the screen's edge and the wheel pan or
zoom. A left drag keeps the surface under its press under the cursor; the keys move the
ground at the picture's middle at one rate at every zoom. Settings' Fixed Camera ("for
ambient mode", stored as `[view] fixed_camera` in user://shell.cfg) locks it orthographic,
at once: Q/E turn to the next cardinal side, T toggles the top view, and orbit drags do
nothing. No key frees or locks it.

**Fixed-view panning and zoom**: mouse drag, arrows/WASD, gamepad left stick, eased. `x` turns round the ring
without end. The renderer turns its raster by whole pixels (a uniform in `voxel.frag`
that offsets the walk's column, so screen-space effects such as the bloom have no seam);
this node shifts the frame by the fraction left over, with `x` wrapping, so the camera
glides while the world's pixels stay locked to each other. The wheel zooms toward the
pointer (1–4×); zoomed in, `y` pans within the strip, and Home restores the overview.

**Fixed-view animals** (H2): drawn by the renderer's model pass, not stamped into the voxels —
each its baked model in a tile at the raster's scale, placed between pixels at its
interpolated place, turned freely, lit by the walk's light, depth-tested against the walk
(`crates/cubarium-gpu/src/figures.rs`). `[figures]` in the presentation config picks
`animals = "models" | "stamped"`, `turn = "free" | "steps"` and the fades.

**Picking in the live core** uses its surface output, including animal, plant stand and
voxel hits. **Fixed-view picking**: screen point → raster pixel (the fit and the shift inverted) → the ray through
it against the frame's figures (`FigurePick`), the nearest cell in front of the terrain's
own hit (`PickMap::terrain_z`); failing that, the figure with a cell nearest within 5
screen pixels. With `animals = "stamped"`: the renderer's slab walk inverted over the last
pack's body cells, as before.

## Recipes (never a window on the desktop)

```sh
scripts/build-godot-ext.sh --release
# a still of a save (load a copy: the world runs on), 40 ticks then paused
scripts/hidden.sh godot --path game --resolution 1920x1080 res://world/dev_view.tscn -- \
    --load /tmp/…/copy --still /tmp/…/still.png --raster /tmp/…/raster.png
# panned and picked
scripts/hidden.sh godot --path game --resolution 1920x1080 res://world/dev_view.tscn -- \
    --load /tmp/…/copy --pan 0.37 --panned /tmp/…/panned.png --pick /tmp/…/pick.png
# a candidate through show_view
scripts/hidden.sh godot --path game res://world/dev_view.tscn -- --candidate 7 --still /tmp/…/c.png
# frame times (real presentation on Hyprland's hidden workspace)
scripts/hidden.sh --hyprland godot --path game --resolution 2560x720 res://world/dev_view.tscn -- \
    --load /tmp/…/copy --perf 15 --pan-during-perf
```

`dev_view.gd`'s header lists every option. Saves to look at:

```sh
godot --headless --path game --script res://world/tools/found_and_save.gd -- \
    --config ../config/desktop/terrarium.toml --seed 7 --out /tmp/…/t256-s7
godot --headless --path game --script res://world/tools/advance_and_save.gd -- \
    --load /tmp/…/t256-s7 --speed 12 --stops midday:24000,dusk:66000,night:96000 --out-prefix /tmp/…/t256-s7
```

## Legacy (`legacy/`)

The mesh view (`LegacyWorldView`), its organisms, weather, light settings and dev scene:
`scripts/hidden.sh godot --path game res://world/legacy/dev_view.tscn -- --load …`. Data it
reads stays in `data/`.
