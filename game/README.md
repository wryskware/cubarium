# Cubarium in Godot (`game/`)

The Godot 4.7 app. Rust is the simulation (`crates/cubarium-session`); this project is
everything you see and touch (D-0004, `design/handoffs/godot-direction-2026-10-07.md`).
The shell (package C) runs the world through `world/world_view.tscn`, which shows the Rust
renderer's frames (D-0005, H1; `world/README.md`); the mesh view of package B is in
`world/legacy/`.

## Build

```sh
scripts/build-godot-ext.sh            # debug
scripts/build-godot-ext.sh --release  # release: founding a world is much faster
```

This builds `crates/cubarium-godot` (gdext 0.5.5, Godot API 4.7), copies the library to
`game/bin/`, where `cubarium.gdextension` points, and registers the extension in
`game/.godot/extension_list.cfg` so a headless run loads it without the editor ever having
opened the project.

## Run the app

```sh
scripts/run-game.sh            # the session's GPU, and this host's run CPUs
scripts/run-game.sh -- --screensaver                    # fullscreen, resumes what Continue would
scripts/run-game.sh -- --screensaver "World 2"          # a slot under the saves root
scripts/run-game.sh -- --screensaver ~/saves/my-world   # a save folder anywhere
```

Screensaver mode skips the title menu and runs the world fullscreen, the cursor hidden while
the mouse rests. Esc still opens the menu. Quitting saves the world into its autosave first,
as it always does: the menu's Quit, closing the window, or SIGTERM / SIGINT (systemd's stop).
Naming a manual snapshot resumes it, and its progress goes to that world's autosave, so the
snapshot itself stays as it was. A save folder's parent becomes the saves root for that run.
wardian's display mode (`config/wardian/cubarium.service`) runs this.

The launcher keeps the app to the CPUs the host profile names (`RUN_CPUS` in
`config/hosts/$(hostname).env`: the V-cache chiplet, 0-7,16-23, on the desktop), as
`scripts/run-voxel.sh` does for `cubarium voxel`; `CUBARIUM_CPUS` overrides it and
`CUBARIUM_CPUS=` runs unpinned. A plain `godot --path game` lands on the right GPU but
runs on every core.

The project asks for Godot's Wayland display driver (`display_server/driver.linuxbsd` in
project.godot) and falls back to X11 where there is no Wayland. Under Godot's default, X11
through XWayland, Godot picked the 5090 on the two-GPU desktop while the compositor runs on
the 5080, so every frame crossed GPUs (2026-10-08); on Wayland it takes the compositor's GPU.
The launcher also passes `--gpu-index 0` (`CUBARIUM_GODOT_GPU` overrides). The world's renderer
opens whatever GPU Godot reports (`cubarium_gpu::vk::prefer_device`; `CUBARIUM_GPU=<name>`
overrides). Agents' hidden captures on Xvfb need `CUBARIUM_GODOT_GPU=1`: the 5080 cannot
present there.

## Animal rendering per run

`CUBARIUM_ANIMALS` overrides `[figures]` when the renderer starts: `classic` uses the
original stamped voxels; `crisp` uses edged models placed at whole pixels, with eight
headings blended over the config's `turn_blend_s`; `smooth` uses edged models with free
turning and box-filtered subpixel placement; `stepped` uses edged models that hop a voxel
at a time (their drawn place snapped to the world's voxel grid, as the stamped animals
moved) and turn in `turn_steps` headings (16 by default), each change a snap
(`stepped_turn_blend_s = 0`). With no environment override, the config applies
(`[figures] movement = "smooth" | "stepped"`). The renderer logs the effective settings
once at startup.

`CUBARIUM_ANIMAL_AA` overrides `[figures] supersample` (default **2**): a positive
integer giving tile samples per pixel axis. `1` keeps the original model raster;
`2` shades 2×2 samples, smoothing silhouettes and rotated face edging. The edging
stays one output pixel wide. Whole-pixel and Stepped placement downsample aligned
blocks; Smooth+Subpixel shifts the footprint with the anchor. This is a per-run
setting, requiring a restart, and does not affect `animals = "stamped"`.
The atlas lowers the sampling factor with a diagnostic if a frame cannot fit;
exhausted hard budgets report the omitted figure count.

**Settings page** (main menu or pause menu → Settings): Movement **Smooth / Stepped** and
**Subpixel** on/off (Smooth only; greyed under Stepped) apply to the running world on its
next frame, no restart, and are kept per viewer in `user://shell.cfg` (`[animals]`).
Precedence: the config, then the environment at startup; then the viewer's stored choice
as the renderer starts, except for what the environment named for this run
(`CUBARIUM_ANIMALS` names the movement, and with `crisp`/`smooth` the placement;
`CUBARIUM_ANIMAL_SUBPIXEL` the placement), which keeps the environment's value; then any
change made on the page while it runs, which wins over everything. Turn counts and blends
stay in presets, env and config.

From the repository root, compare the same saved world (a slot directory with `meta.json`):

```sh
SAVES=/path/to/saves
SAVE="$SAVES/t256-s7-midday"
CUBARIUM_ANIMALS=classic scripts/run-game.sh -- --saves "$SAVES" --no-autoload
CUBARIUM_ANIMALS=crisp scripts/run-game.sh -- --saves "$SAVES" --no-autoload
CUBARIUM_ANIMALS=smooth CUBARIUM_ANIMAL_AA=2 scripts/run-game.sh -- --saves "$SAVES" --no-autoload
CUBARIUM_ANIMALS=stepped CUBARIUM_ANIMAL_AA=2 scripts/run-game.sh -- --saves "$SAVES" --no-autoload
```

After each app launch choose **Load** and the same slot (`t256-s7-midday` above). Quit
between runs; loading leaves the save unchanged unless you explicitly save over it.
For `cubarium voxel`, build with `cargo build --release -p cubarium`, then run:

```sh
CUBARIUM_ANIMALS=classic target/release/cubarium voxel --config config/desktop/terrarium.toml --load "$SAVE" --sink gpu --gpu-target window
CUBARIUM_ANIMALS=crisp target/release/cubarium voxel --config config/desktop/terrarium.toml --load "$SAVE" --sink gpu --gpu-target window
CUBARIUM_ANIMALS=smooth target/release/cubarium voxel --config config/desktop/terrarium.toml --load "$SAVE" --sink gpu --gpu-target window
CUBARIUM_ANIMALS=stepped target/release/cubarium voxel --config config/desktop/terrarium.toml --load "$SAVE" --sink gpu --gpu-target window
```

For the wide world choose `wide-s1-midday` in both and use
`config/desktop/terrarium-wide.toml` for `cubarium voxel`.
`CUBARIUM_ANIMAL_TURN=free` or a positive integer (headings per turn, e.g. `16`; under
`stepped` only the count applies, its headings are always stepped) and
`CUBARIUM_ANIMAL_SUBPIXEL=0|1` (smooth only) apply on top of any preset, or the config if no preset is
given: e.g. `CUBARIUM_ANIMALS=crisp CUBARIUM_ANIMAL_TURN=free CUBARIUM_ANIMAL_SUBPIXEL=1
scripts/run-game.sh`. Invalid values stop startup with the valid values named.

## Plant rendering per run

`CUBARIUM_PLANTS` overrides `[figures] plants` when the renderer starts:

- `stamped` draws plants in the world's voxels, still, exactly as before.
- `models` (the default since Wrysk picked it, 2026-10-08) draws every trunk and crown cell in the plant pass
  (`crates/cubarium-gpu/src/plants.rs`). At rest it is the stamped picture, pixel for pixel.
  - **Sway:** each plant leans in a breeze. The root stays put; the top moves most; a
    short plant barely moves.
  - **Grow-in:** a plant appearing, growing a model step, changing foliage state or going
    changes voxel by voxel. Each voxel scales in or out from its own centre over
    `[plants] grow_s`, staggered root up (`order = "centre_out"` for axis out). The whole
    change takes `foliage_fade_s`, and the stamp's cell-by-cell foliage cross-fade is
    off.

Any other value stops startup with the valid values named. The startup log line
`cubarium animals: …; plants=…` reports the effective setting. The setting needs a
restart.

The knobs live in `[plants]`; the defaults are in `crates/cubarium/src/voxel/plant_motion.rs`:

- `supersample` (layer samples per pixel axis, 1–4)
- `grow_s`, `order`, `jitter`
- `bend`, `max_tip_voxels`, `bend_exponent`, `lag_s_per_voxel`, `direction`
- `species.<name>` (sway multipliers; `glowcap = 0`)

The breeze is in `[plants.wind]`:

- `period_s`, `rise_s`, `hold_s`, `fall_s`: one gust packet a period, exactly calm
  between packets
- `flutter`, `flutter_s`, `peak_vary`, `peak_s`
- `sweeps`: whole periods the gust front takes to go round the ring
- `flutter_waves`
- `shower_gain`, `storm_gain`: rain strengthens it

From the repository root:

```sh
SAVES=/path/to/saves
CUBARIUM_PLANTS=models scripts/run-game.sh -- --saves "$SAVES" --no-autoload
CUBARIUM_PLANTS=stamped scripts/run-game.sh -- --saves "$SAVES" --no-autoload
```

With `cubarium voxel`:

```sh
CUBARIUM_PLANTS=models target/release/cubarium voxel --config config/desktop/terrarium.toml --load "$SAVE" --sink gpu --gpu-target window
```

Plants behind water (a fall, a pool's surface) are drawn still by the walk, under the water's
colour. Cells in water are drawn the same way.

## Run headless (no window)

```sh
godot --headless --path game              # opens the shell at the title menu
godot --headless --path game --script res://tests/smoke.gd -- --out /tmp/smoke-save
```

`main.tscn` opens the title menu and waits; it does not accept `--seed` or automatically
found a world. `--new` opens the picker. The smoke test draws two terrain candidates, founds and
runs one, steps 100 ticks, queries, takes a view, saves and loads; it prints `PASS`/`FAIL` lines and
exits non-zero on a failure. `--headless` never opens a window; anything that needs one goes
through `scripts/hidden.sh`.

**Dev metrics** (backslash `\`, or the pause menu's Dev metrics; back or Esc closes it): the study
recorder's per-minute rows, the same numbers `voxel_census vitals=` writes and the
training harness reads (`query("vitals")`, `crates/cubarium-session/src/vitals.rs`), as an
animal table by lineage with grouped columns, a plant table, and line charts. Every column
header's tooltip is the column's meaning and unit. Rows start fresh at each load and keep
`[vitals] span_s` (default 6 h); `[vitals] enabled = false` turns the recorder off.
`tests/metrics_test.gd -- --open SAVE` checks it headless (without `--open` it founds a
terrarium first); with `--shots DIR` under `scripts/hidden.sh` it takes two pictures.

**Dev panel** (the apostrophe `'`, again to close): `ui/dev/dev_panel.gd`, a narrow strip on the
right edge (its button docks it left) with no fade, scrim or pause; the world runs and takes the
pointer round it, and its controls never take the keyboard focus. At the top the world's camera
pictures a second and the time per picture (`stats()`'s `free_frames`), the GPU's time per picture, the pictures the view shows a second
and Godot's loop. Then the Settings tab's rows, each calling the shell's own Settings handler
(so both store and show the same thing), and Dev rows the Settings tab does not show (falling
water, water look, edges, surface, readback, building models: this run only; ray queries and
GPU frame handoff, stored under [view] and marked "restart"). A row is one entry in
`declare_rows()`. `tests/dev_panel_test.gd -- DIR` checks it headless;
`tests/dev_panel_shots.gd` takes its picture.

**Field guide** (G, the pad's Y, or the pause menu's Field guide; back or Esc closes it to
where it was opened; it never changes the pause state): `ui/field_guide/field_guide.tscn`,
laid out in the editor from `ui/neon/` and opened there it shows round 3's Lanternjaw page.
The order, swatches and text come from `data/field_guide.md`; sizes, diets, prey and
eaten-by from `query("guide")` (the running world's config,
`crates/cubarium-session/src/guide.rs`); counts from `populations`, the 36 bars from
`history`, the clock from `clock`. List rows and chips are `species_row.tscn` and
`species_chip.tscn`; plates come from `scripts/make-field-guide-plates.sh`. Inside it the
pad's Y is Show in world. `tests/guide_test.gd -- --open SAVE [--shots DIR]` checks it.

**Map editor** (title hub → Map editor): `ui/map_editor.tscn` / `ui/map_editor.gd`, in
Wrysk's layout D using the neon kit. Terrain creates a flat blank (optional ground height)
or generates dry terrain from a catalog size, preset and seed. Map names, saves a view
thumbnail, lists and loads `user://maps`, and returns to the title. The bottom bar's right
button hides and restores the panel; its badge counts unseen notices plus the session's
check errors.

Checkpoint 2 (`design/handoffs/map-editor-2-contract-2026-10-24.md` §3) adds **Water**
(Add water, Rebuild, prominent when the inputs are stale; run/pause and speed; the books;
spring rate, supply, supply left, seep and stream; outlet; water table, lake level and raised
lakes with their validity), **Life** (mode, Populate, which asks before replacing life, the
entry, refused and approximate counts) and **Checks** (Run checks with progress and Cancel;
rows grouped as errors, expectations and removed by edits, each "as of tick N" and marked
out of date when its revisions are not the current ones; a row with a place flies the
camera there). The Water stage's tool row holds Hose, Drain and Spring, enabled once the
map has water; an armed tool takes the world view's `tool` slot (left button). Hose and
drain send the volume accrued each poll at `free_pick().cell` plus its face normal; Spring
places at that cell. A shared Cancel beside the progress bar calls the binding's `cancel()`.

Checkpoint 3 (`design/handoffs/map-editor-3-contract-2026-10-24.md` §6) adds the **Terrain** tools
(Raise, Lower, Flatten, Smooth, Paint) as held brushes (`ui/map_brush.gd`: one step in flight,
samples coalesced per column while waiting, `dt_s` since the last send capped at `max_dt_s`,
`stroke` per press, `end: true` on the release's last step or `stroke_end`), the bar's brush size
(radius in cells) and **History** (Undo / Redo, Ctrl+Z / Ctrl+Shift+Z, the label, cleared and
trimmed text, a chunked undo's progress without Cancel), strength, paint material and depth and
the **top-down view** (relief or heatmap from `map_heightmap()`, refetched only when `t` moves)
in the Terrain tab. **Life** gains the catalog picker (display names only), Place, Move, Remove,
Den (designate, pick, move) and the Cover brush, the paged entry list with refused reasons and
fly-to, and Fill around / Replace. Water shows the faded volume beside a prominent Rebuild and the
brush-water mode as dev text.

| Binding (GDScript) | Reply / returns |
|---|---|
| `map_add_water({}) -> int`, `map_rebuild_water() -> int` | `{ok, water}` (Rebuild adds `applied`); ops `add_water`, `rebuild_water` |
| `map_edit(cmd) -> int` | `hose`, `drain`, `spring`, `outlet`, `water_table`, `lake_level`, `raised_lake`, `water_run`, `water_step`, `life_mode` |
| `map_populate({replace?, counts?, tries?}) -> int` | `{ok, placed, life}` or `{error, refused?, rejection?}` |
| `map_life_apply() -> int` | `{ok, applied, refused, approximate}` |
| `map_checks_run() -> int`, `map_checks_cancel()`, `map_checks()` | `{ok, run}`; —; `{revisions, quick, background, rows}` |
| `map_edit(cmd) -> int` (checkpoint 3) | `sculpt` `{kind, stroke, samples, radius, strength?, falloff?, dt_s, target_y?, end?}`, `paint` `{material, depth, stroke, samples, radius, end?}`, `stroke_end` `{stroke}`, `undo`, `redo`, `brush_water` `{mode}`, `life_place` `{kind, code, at: {face} \| {aloft}, stage?, heading_rad?, fullness?, pack?}`, `life_remove` `{id}`, `life_move` `{id, at}`, `life_den` `{code, face}` \| `{pack, face}`, `life_cover` `{stroke, samples, radius, code, amount, clear?, end?}` |
| `map_populate({fill?, replace?, …}) -> int` | with entries and neither flag: `map_populated`; `fill` keeps the entries and fills round them |
| `map_heightmap()` | `{t, width, depth, height, top}` as last made (`t` its own revision): `top` is u16 LE per column (`z·width + x`), `0xFFFF` no solid; waits while the sim's command point holds the editor. `map_heightmap_try()` never waits: `{}` while it is held |
| `map_life_catalog()` | `{lineages: [{code, display, stages, pack, flyer}], species: [{code, display, stages}]}` |
| `map_life_entries({kind?, offset?, limit?})` | `{total, entries: [{id, kind, code, display, face, stage, pack, placed, refused}]}`; `map_life_entries_try(filter)` never waits: `{}` while the editor is held |
| `map_life_pick(free_pick())` | `{id, kind, code, display, face}` or `{}` |
| `map_state()` additions | `sculpt {brush_water, carry_life, stroke, faded_m3, limits}`, `undo {can_undo, can_redo, undo_label, redo_label, depth, redo_depth, bytes, budget_bytes, trimmed, working}`, `heights_t`, `water.stale_why`, `life.{dens, fill_ready, route_cache}` |

The screen uses the real binding only when every method in `METHODS` exists, so a 1a
build keeps selecting the fake. The editor uses the existing free camera and stays separate from
living-world saves, Continue and colony controls. Custom dimensions are not offered yet:
the map contract takes size ids from the New world catalog.

The screen calls the `map_*` session API in
`design/handoffs/map-editor-1a-contract-2026-10-24.md`. While those methods are missing,
it selects `tests/map_session_fake.gd`, shows an explicit UI preview label and the title
hub's existing stand-in art, and writes no maps to disk. A complete binding automatically
uses the real session. Save waits for the installed map's view before capturing its PNG.
`tests/map_editor_test.gd` checks the UI contract headless against the fake, with the Rust
renderer disabled; without the extension it runs the editor alone and prints SKIP for the
shell's checks. `tests/map_editor_shots.gd -- --out DIR` captures Terrain, Map, the hidden
panel, the checkpoint 2 Water, Life and Checks states and the checkpoint 3 brushes, undo, hand
life, new check rows and top-down view at 1920×1080 through
`scripts/hidden.sh` (llvmpipe with `--rendering-driver opengl3` when no extension is built). Submit checks and captures through
labd per `WORKING_POLICY.md`.

`tests/quit_test.gd -- --saves DIR --at draw|founding|running [--via menu|tree]` quits while
terrains are drawn, while the pick is founded, or with a world running. **Every test here
must exit 0, not 139**: the extension stops and joins its own threads before Godot unloads
it (sessions, renderers, the sky-plane and sun-visibility workers; a backstop stops any
still alive at the extension's deinit), and it is linked `-z nodelete` so the process-wide
worker pools it cannot join (water, bevy tasks) and cancelled draws end with the process.
A SIGSEGV after the last line means a thread was left running in the unloaded library.

**New world → Terrain → Saved maps** lists the editor's maps under `user://maps`.
Cards read only metadata and the saved thumbnail, show the map's name, dimensions and
generator/seed, and keep its terrain, climate and water settings fixed. Found this world
loads by directory through `found_map_into`, with the normal founding progress, Cancel,
named refusals and a separate world home/autosave. The source map stays unchanged.
`tests/new_world_maps_test.gd` checks the picker headless without a renderer;
`tests/new_world_maps_shots.gd` captures the real editor → card → living-world path.

## Making saves without Godot

`cubarium-world` is a headless Rust tool in `cubarium-session`, with no GPU or
presentation dependencies. Build and run it from the repository root:

```sh
cargo build --release -p cubarium-session --bin cubarium-world
target/release/cubarium-world found --config config/desktop/terrarium.toml --seed 7 --out /tmp/world
chrt -i 0 nice -n 19 scripts/run-study.py --slot 0 -- target/release/cubarium-world advance \
  --threads 8 --load /tmp/world --stop dawn --stop midday --stop dusk --stop night --out-prefix /tmp/day
```

`found --spec world.toml` (or `.json`) accepts the same `WorldSpec` keys listed
below; unknown keys fail. Spec paths are relative to the working directory.
`--seed` overrides its seed; `--empty` leaves out plants and animals.

`advance` steps unpaced using the normal simulation step. Stops run in argument
order: `tick:N` is an absolute world tick, `minute:M` is absolute simulated minutes
since tick 0, rounded up to a tick. `HH:MM` means the next crossing on the 24-hour
day clock, strictly after the loaded state or preceding stop. Named stops use
the world's sunrise and sunset phases: `dawn` is sunrise, `midday` is the midpoint
of daylight, `dusk` is sunset, and `night` is the midpoint of the following night.
Clock stops wrap as needed and require cycle mode; local/off clocks cannot be
advanced by simulation ticks. Clock saves land within one tick of the target.

Every stop writes a normal game-loadable save with `meta.json`, e.g.
`/tmp/day-dawn`, `PREFIX-tick-2000`, `PREFIX-minute-2.5`, or `PREFIX-06-30`.
Duplicate names and stops earlier than the current tick fail. Progress prints
tick, simulated seconds and ms/tick every three seconds; final timing excludes
load/save time. `--threads N` works on either command (0 uses config/default), and
all workers inherit the launcher's CPU affinity without widening it. See
`cubarium-world --help` and `cubarium-world advance --help`.

## `CubariumSession`

`CubariumSession.new()` is an empty session. Edits and live colony/pick queries may wait
up to 5 s for a command point; their `*_send` forms return tickets at once. Drawing candidates,
founding, loading and saving run off Godot's thread and report through `status()`,
`candidates()`, `founding()` and `take_notices()`. Paths are filesystem paths
(`ProjectSettings.globalize_path(...)`).

**Terrain first** (2026-10-08): a candidate is a bare terrain — generated, lake-gated and
checked for room for the founders, nothing founded — so a batch takes seconds and a reroll
is cheap. Only the picked one is founded (`promote`), on its own terrain: the founding never
changes it. A refused placement is tried again on the same terrain with the weather and the
keyed draws re-keyed (up to 3 tries, fewer when two tries running are refused for the same
reasons); when every try is refused the founding fails with a plain message and the
candidates stay to pick from.

**Seeds are Strings** across the binding: Godot's ints are signed 64-bit and seeds are
unsigned. Every `seed`/`placement_seed` returned is a decimal String; a spec's `seed` may be
a String (up to 18446744073709551615) or an int (negative values keep their unsigned bit pattern).

| call | what |
|---|---|
| `generate_candidates(spec: Dictionary, count: int) -> String` | draw `count` terrains in parallel (candidate `k` takes `seed + k` when a seed is given); `""` or why not. Spec keys: `config`, `size` `[w,h,d]`, `terrain`, `climate`, `seed`, `sets`, `empty`, `water_level_m` (a terrarium's water table; the picker's Low/Medium/High are 0.375/0.75/1.125 m); unknown keys refused |
| `regenerate_candidates(spec: Dictionary, seeds: Array) -> String` | one candidate per seed (`null` draws one): the same terrains again, e.g. at another water level |
| `candidates() -> Array` | `index`, `state` (generating/ready/failed/cancelled), `seed`, `label`, `error`, `summary`, `populations` (empty until founded), `terrain` (hash of the terrain), `feasible` (whether the founders could all be placed on the bare terrain; a drawn terrain is offered only when true), `notes` |
| `candidate_ref(i: int) -> Dictionary` | a ready candidate's `source` (this session) and `candidate` (i), all the renderer's world view needs to draw it (`show_view`); empty while it is drawn. Converts nothing, so it costs Godot's thread nothing |
| `candidate_view(i: int) -> Dictionary` | a ready candidate's whole view (every chunk, for the legacy mesh view and the stub; slow on the wide world, so the picker uses `candidate_ref` with the renderer), also naming its `source` and `candidate` |
| `promote(i: int) -> String` | found candidate `i` on its own terrain and run it once founded (the rest are dropped then); `""` once started or why not |
| `founding() -> Dictionary` | `state` (idle/founding/done/failed/cancelled), `candidate`, `seed`, `terrain`, `phase` (settling, shower, draining, lake_rest, stream_watch, placing, starting), `phase_label`, `progress` (0–1 through the current try), `attempt`/`attempts`, `placement_seed`, `elapsed_s`, `error`, `label` |
| `cancel()` | stop the terrains being drawn and the founding in flight; ready candidates stay |
| `workers() -> int` | candidate and founding threads still running |
| `load(dir: String)` / `save(dir: String)` / `close()` | a save is a directory with `meta.json`; a save from another version is refused (`load_failed` notice) |
| `command(line: String)` | the console (`p`, `s N`, `speed X`, `r`, `i X Y Z`, …) |
| `edit(json: Dictionary) -> Variant` | apply a world-edit object or `{"colony": …}` at the next command point (also while paused); waits up to 5 s and returns the JSON reply |
| `edit_send(json) -> int` | `edit` without the wait (HUD-NONBLOCK): sends the edit now and returns a ticket at once; take the reply on a later frame with `take_reply` |
| `map_blank(spec: Dictionary) -> int` | `{size: <catalog id>, kind: "flat", ground_m?: float}`; make and install a dry editor map; ticket reply `{ok, map}` or `{error}` |
| `map_generate(spec: Dictionary) -> int` | `{size: <catalog id>, preset: <terrain preset id>, seed: int}`; dry terrain through the candidate path; ticket reply `{ok, map}` or `{error}` |
| `map_save(dir: String, name: String, thumb_png: PackedByteArray) -> int` | staged map save with thumbnail; absolute directory; ticket reply `{ok, info}` or `{error}` |
| `map_load(dir: String) -> int` | validate and install an editor map; ticket reply `{ok, map}` or `{error}` |
| `map_state() -> Dictionary` | never waits for work: `{state: "none"\|"working"\|"ready"\|"failed", op, progress, label, error, map, dirty}`; `cancel()` cancels pending work before commit |
| `map_info(dir: String) -> Dictionary` | `map.json` only: `{name, width, height, depth, voxel_m, topology, provenance, format}` or `{error}` |
| `map_list(root: String) -> Array` | metadata for each subdirectory, never reads terrain; bad entries carry `error`; missing root is empty |
| `found_map_into(dir: String, spec: Dictionary, home: String) -> String` | found a saved map asynchronously; `spec` supplies today's ecology, the map fixes geometry/climate/water; returns `""` or an immediate refusal, followed through `founding()` and `cancel()`; `home` is separate from the read-only source |
| `query_send(name, args) -> int` | `query` without the wait: `colony`, `colonist`, `jobs_at` go to the loop now; other reads answer at once; returns a ticket |
| `take_reply(ticket) -> Dictionary` | never waits: `{state: "pending"}`, then once `{state: "ready", reply}` (a read's refusal as `{error}`), or once `{state: "lost", why}` with `why` `closed`, `replaced` (dropped on close/load/install), `loop_gone`, `no_reply` (an edit/read unanswered within 60 s; long map work uses explicit cancellation) or `unknown`; a settled reply nobody takes is forgotten 60 s later (`cubarium_session::replies`) |
| `edit({colony: {op: "designate", kind, box, layer, face}})` | `kind`: `fell`, `gather`, `hunt`, `dig`, `dump`; `box`: `{x: [start,length], y: [min,max], z: [min,max]}` in cells, inclusive y/z, canonical wrapped x interval; `layer`: `top` or `slice` (equal y bounds); `face`: axis unit normal. Resolves targets before applying; no targets is a refusal |
| `edit({colony: {op: "paint", kind, at, radius, animals, stands?, priority?}})` | P1 brush: `fell`, `gather`, `hunt`; `at` is deduplicated picked voxel cells in stroke order; horizontal radius in cells, x wrapped, resolved at each column's top; `animals` retains hunt clicks; `stands` (PICK-STAND) the picked plant stand ids (`free_pick`'s `stand`), which fell and gather take by their own filters (hunt ignores them). A picked cell on or in front of a vine-bearing wall face also joins gather's sites (a vine hangs below its column's top). Smart filters share job checks; one order per stand/animal, one gather order for the sites. Normal dots when absent; dev `instant` skips delivery. Invalid or empty strokes apply nothing |
| `edit({colony: {op: "priority", id, dots}})` | set an existing order's priority dots within the running world's levels |
| `edit({colony: {op: "cancel", id}})` | cancel a designation or blueprint, release jobs/claims, cancel its pending ops and return supplied stock; built cells retain embodied stock |
| `edit({colony: {op: "spawn", at, n}})` | dev placement of `n` real colonists near `at` in metres through the existing body placement rules; returns actual count and first animal id |
| `edit({colony: {op: "blueprint", kind, at, face, wall?}})` | place a `store`, `workbench` or `shelter` blueprint on solid ground; `at` is the floor cell and `face` must be `[0,1,0]`. Build orders open at once. A shelter's optional `wall` is `timber`, `stone` or `earth` (default: `dig.shelter_wall`) |
| `edit({colony: {op: "unlock", what}})` | CONTRACT shape; currently refuses with a reason because the contract has no unlock state |
| `query("colony", null)` | live CONTRACT `ColonyReply`: colonists (job, phase, blocked reason, carry, needs, position), designations, stores/lots, loose stocks and terrain backlog (`ops`, `next_flush_tick`) |
| `query("jobs_at", {cell: [x,y,z], animal: id or -1, stand?: id or -1, face?: 0..5 or -1})` | `{jobs, target, species}` from the same brush filters; `stand` and `face` are `free_pick`'s (PICK-STAND): a stand id names that stand (a crown pick), else a stand rooted on `cell` when its top face (or no face) was hit; a wall cell hit on a covered face, or the air cell in front of one (vines drawn as cells), is the vine; fixed order `fell`, `gather`, `hunt`; target `stand`, `vine`, `animal`, `ground` or `none`; species uses the field guide's name or null. Bare ground and empty space offer no P1 brush jobs |
| `query("colonist", {id})` | live CONTRACT `ColonistReply`: the colonist row plus designation, target, destination, pending op and progress; missing or invalid id returns `{error}` |
| `pause()` `resume()` `set_speed(x: float)` `step(n: int)` | run control |
| `status() -> Dictionary` | `running`, `paused`, `speed`, `tick`, `generation`, `loading`, `saving`, `label`, `last_error`, `step_ms`, `feed_ms` |
| `query(name: String, args) -> Variant` | `summary`, `clock`, `environment`, `populations`, `run`, `snapshot`, `animals`, `animal` `{id}`, `history` `{since}`, `guide` (per species: body, diet with sources, prey, height, eaten-by, from the running world's config), `species`, `status`, `candidates`, `founding`, `spec` `{spec}` (its landform kind, `water_level_m` and the water steps), `saves` `{dir}`; `{"error": …}` on a refusal |
| `subscribe_view()` `unsubscribe_view()` | the view feed is built only while a subscription is held (RB-FEED); each `subscribe_view()` makes the next `take_view()` full |
| `take_view() -> Dictionary` | see below |
| `take_events() -> Array` | life events since the last take: `tick`, `animal`, `kind` (born, meal, kill, injured, died, …) and the kind's fields |
| `take_notices() -> Array` | console replies; `saved`/`save_failed`/`loaded`/`load_failed` with `path` and `meta` |

Editor maps install atomically with life and water paused, their declared outlet state, and no
save home. They remain available to the renderer and free camera; `status().running` is false,
so Continue, autosave and signal-save skip them. Gameplay commands, edits and world saves refuse
with `editor_map`; use `map_save`. Map replies contain `{name, size, width, height, depth,
voxel_m, topology, provenance: {generator, seed}}`. Fixed sizes use New World's
`data/catalog.json` (including `w512`); `custom` needs dimensions and is refused by this API.

Colony edits return `{ok, id, ids, count, error}` from `cubarium-voxel-colony/src/query.rs`: malformed payloads
return `ok: false`, `id: null`, `ids: []`, `count: 0` and a reason, with nothing applied. Unknown
fields are refused. An accepted designation's count is its cells/sites/targets; cancellation
counts one record. `ids` lists every newly created designation (empty for edits that create none).
`query("colony")` also returns `orders: {levels, normal}` for priority controls,
designation `at` in metres (null without a place; hunts follow the animal), and each
`not_delivered` row's `from` in metres (null without a known launch origin), `launched_tick`,
`eta_tick` and `eta_s`. A valid spawn may place fewer than requested when placement runs out of
suitable faces; its count is authoritative. Queries read at the next command point, waiting
up to 5 s, so an acknowledged edit is visible even while paused. JSON shape fixtures are in
`game/tests/colony_fixtures/`, generated by the colony crate's `colony_fixtures` example.

`WorldRenderer` (`crates/cubarium-godot/src/renderer.rs`) is the Rust renderer for a world
view: `start(config, root, screen, fps)`, `attach(session)` / `detach()` (it hooks into the
session's loop), `show_candidate(session, i)`, `take_frame()`, `set_view_x`,
`set_highlight`, `pick`, `animal_at`, `stats`, `release`. `world/world_view.gd` is its one user.

| free camera call | what |
|---|---|
| `free_world_screen(p: Vector3) -> Vector2` | `p` in voxels; picture pixels in the newest frame's camera, or `(-1,-1)` behind it or before a frame is known |
| `free_set_focus(p: Vector3)` | focus the free camera at voxel point `p`, preserving yaw, pitch and zoom |
| `free_pick() -> Dictionary` | what the cursor is over (a frame behind it): `at`, `animal` (−1 none), `stand` (PICK-STAND: the plant stand id whose drawn cell is hit, read from the renderer's own stand-owner grid at that cell; −1 for none: terrain, sky, an animal, a mark, a log, a vine), `sky`, and over a surface `cell`, `face` (0 −z, 1 +y, 2 +z, 3 −x, 4 +x, 5 −y), `kind` (1 terrain, 2 a stamped plant or animal cell, 3 an animal model the figure pass drew there: `cell` is then the cell it stands in), `material`, `depth`; `animal` (FIGURE-PICK) is the animal whose drawn body covers the pixel, nearest the camera, never one hidden behind terrain or a plant, else one with a body cell within the pick radius (and half a voxel) of the cursor; `{}` before a pick |

## The view

`take_view()` returns what changed since the last take — every chunk on the first take after
a world is installed or a `subscribe_view()` (`full`), and whenever `generation` moves (a load
or a promotion: drop everything). The session builds this feed only while a `subscribe_view()`
is held; without one `take_view()` carries just the world's shape (the live game draws through
its renderer and does not subscribe). Changes between takes are unioned, so a slow reader never misses one.

- `dims`, `chunk_dims` (Vector3i), `chunk_size` (16), `voxel_m`.
- `chunk_coords: PackedInt32Array`, three per chunk `(cx, cy, cz)`; `voxels: PackedByteArray`,
  `3 · 16³` bytes per chunk in the same order: a material plane, a free-water plane and a
  pore-water plane, each `x` fastest, then `y` (up), then `z` (depth):
  `(lz · 16 + ly) · 16 + lx`. Material: 0 air, 1 bedrock, 2 rock, 3 soil, 4 stone wall,
  5 door, 6 timber wall, 7 earth wall (4 to 7 are built by the colony, never generated). Water: 0–255, the
  void (free) or pore fraction full; free water above the feed's `WATER_EPSILON` is never 0. Cells
  past the world's edge read as air.
- `tick`, `animals` (`ids`, `species`, `pos` (x, y, z metres, three each), `heading`,
  `state`, `mobility`, `stage`, `flags`, `size`), `plants` (`ids`, `species`, `site`
  (x, y, z voxels), `growth` (0–1), `foliage`), `sky` (`day`, `day_phase`, `hour`,
  `daylight`, `sun_elevation`, `cloud_cover`, `fog`, `rain`, `rain_m_per_s`,
  `temperature_c`, `rh`, `strike`).
- What the ids and codes mean: `query("species", null)` (lineages, plant species, states,
  mobility modes, life stages, flag bits, materials). A new species is a new row there, not a
  binding change.

The additional view columns are packed as follows. `I32`, `I64`, `F32`, `F64` and `Byte`
below mean Godot's corresponding `Packed*Array`. Animal, plant and carcass columns are
complete newest-tick lists on every take with a frame; absent ids remove the old records.

- `animals.flags` adds `starving` (named in `species.flags`), using the legacy presenter's
  reserve/body condition. `animals.riding_host: I64` holds the host id, or −1.
- `animals.wall_toward: I32` has two values per animal `(dx, dz)`, the unit direction into
  its wall; `(0, 0)` without a wall climb. Heading describes travel, and on descent the
  wall is behind that direction. These are world x/z directions, not face codes.
- `plants.moisture: F32` is the simulation's last moisture factor (0–1).
  `plants.wilt: Byte` is the legacy quantised wilt level, named by `species.wilt_levels`
  (0 turgid, last level fully wilted).
- `plants.ripeness: F64` is the legacy accent input: nectar present (0/1), else
  fruit/full fruit capacity (0–1), else parcel/propagule package (may exceed 1).
  `species.plant_ripe_at` names the shared threshold at which the bloom opens.
- `plants.parcel_fullness: F64` is parcel/propagule package (0 for a zero package);
  this remains the seed parcel even for nectar/fruit species.
- `plants.foliage_offsets: I32` has plant-count + 1 entries, beginning with 0.
  Plant i's model layer indices run bottom-up through
  `[offsets[i], offsets[i+1])` of `foliage_stock: F64` and `foliage_capacity: F64`.
  Divide stock by capacity, or use 0 for nonpositive capacity, for the exact fraction
  the old `keeps` rule reads. Entries include all supported model indices (currently 4);
  an index absent from the current growth stage carries whole-stand stock/capacity,
  preserving the old fallback when a neighbouring model step has another layer.
- `carcasses` has `ids: I64`, `species: I32` (animal lineage ids), `pos: F32`
  (three metres x/y/z each, y at the support cell's top), `heading: F32` (radians),
  `state: Byte` (named by `species.decay_states`), `remaining: F32` (carrion/original
  organic matter, clamped 0–1; decreases as decay advances), and `organic: F32`
  (original organic matter for body sizing). A carcass id is its support-cell address
  `(y · depth + z) · width + x`, scoped to the generation, **not** the dead animal id:
  the simulation retains no animal identity on a carcass and a replacement at that site
  reuses the address.

`marks` and `vines` are sparse **replacement lists per returned terrain chunk**. Each has
`offsets: I32`, chunk-count + 1 entries beginning with 0; records for `chunk_coords` entry i
are `[offsets[i], offsets[i+1])` in every column (three times that range for `site`).
Replace that chunk's whole list, including with an empty list. Chunks resend when terrain,
water, any mark, or any vine record changes; all share the same union between takes.
Sparse records avoid dense empty surface planes and use the established generation/load
reset contract. Coordinates below name the **support/rock voxel**, in global voxels.

- `marks.site: I32` is x/y/z, three each; `kind: Byte` is named by
  `species.mark_kinds` (log, litter, carrion, glassfilm), `species: I32` is −1,
  `stock: F32` is organic stock, and `strength: F32` is glassfilm's stock/capacity clamped
  0–1, otherwise 1. Logs/litter/carrion use the legacy minimum visible stock; seed banks
  draw no mark (Wrysk, 2026-12-05). Film strength is the uneased target;
  easing belongs to the presenter.
- `vines.site: I32` is rock x/y/z, three each; `direction: Byte` names its outward face
  via `species.vine_directions`; `owner: I64` is the vine id; `density: Byte` and
  `accent: Byte` are named by `species.vine_densities` and `species.vine_accents`.
  `flags: Byte` is named by `species.vine_flags`: rooted, hanging, emissive (flower
  mouth). The emissive bit identifies the accent's luminous texels, not the whole face.
- `vines.tile: I32` is the shared legacy `VineCell::tile` selection, flattened as
  `row · 256 + column`, where `row = 3 · set + density` and
  `column = 16 · mask + (exits & mask)`. The layout is named by `species.vine_tiles`;
  its accent row is separate, with bud/flower/fruit in columns 0/1/2. The feed retains
  every covered face, including inside corners sharing an air voxel. A face's tile can
  change when a neighbour changes, including across chunk borders.
