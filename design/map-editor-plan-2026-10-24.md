---
design_status: exploration
last_reviewed: 2026-10-24
decision_refs: []
---

# Map Editor: a plan (revision 2)

Wrysk asked for a terrain/map viewer that grows into an editor. It is its own mode off the main
screen, separate from New world. It offers generation and blanks, three separate steps
("generate terrain only", "add water", "populate world"), tools such as "erode" (one unit),
add water and add a spring, and save/load. New world loads saved maps. Generated terrain stays
the main path: "i dont wanna design every asteroid, cube world by hand. maybe edit some. or give
players the option too."

This revision folds in Astra's review (`design/7_Research/astra-map-editor-review-2026-10-24.md`)
and Wrysk's answers of 2026-10-24. It replaces the first version (c0f6010b). Where it departs from
Astra, §12 says why.

This is a plan, not a decision. **The look and layout of every screen are Wrysk's** (D-0006,
`design/0_Canon/DECISIONS.md:77`, and their standing rule on art and UI direction). Nothing here
picks one.

## 0. Wrysk's calls (2026-10-24)

These are Wrysk's own answers. They steer this plan. They are **not** canon ledger entries.

1. **How life gets onto maps.** "id have automatic population as an option. then allow hand edits
   after. if you do hand edits before, thats okay too and it can add more while like keeping those
   constraints but flagging any problems. a simpler version of that might be like being able to
   designate where the veilhound den is. and honestly, if the founding checks could run in real
   time as you place things that would be way better. like list errors or expectations."
2. **Checks.** "every check should be async obviously, but quick and longer background is fine.
   also could be like "run checks" button they manually press and has a progress bar while it
   does the background check."
3. **Editing terrain after water and life.** The options were stale-and-rebuild, live, or locked.
   Wrysk picked live: "i like B. like if we ran the water sim during the map editor, thatd be
   kinda cool. placing water could be like a brush or hose that fills at that location. if it ends
   up being way too costly, we could like fade out water and have the rebuild button."
4. **Life on terrain that moves.** "i mean i think you just delete plants or animals on terrain
   that moves. unless its easy to move them with the terrain but not sure how easy that is to
   figure out."

**Defaults taken for Wrysk, vetoable:**
- Flat blank first; bowl and gentle noise later.
- Maps in their own list (`user://maps`), shown in the editor and in New world.
- A developer look first, built from today's neon components.
- Erode-unit strength measured before it is fixed.

**Control layout (Wrysk's call, 2026-10-24, on `design/ui/map-editor/option-{a,b,c,d}.png`):** "option D, but i think
that window can also collapse into a top bar. or instead like be able to hide and is a button on the right of the bottom
bar so you can see the whole map better. also instead of "hold right click" for tools, what if we just show a list of
icons for the tools in that area." So: option D's bottom bar and tabbed panel (Terrain / Water / Life / Checks / Map);
the panel hides or collapses from a button at the right end of the bottom bar, leaving the whole map in view; tools are a
row of icons in the bottom bar, not a hold-right-click ring.
Also (Wrysk, same day): "in the editor, make sure show panel also has like an icon next to it or a warning when it has
notices like checker errors." So the hide/show button carries a badge (an icon and count) whenever the hidden panel holds
notices: check errors, failed saves or generations.

**More from Wrysk, same night (verbatim):** "also would be cool if editor somewhere showed you a top down view with a toggle
to see it as like a colored elevation map using the standard heatmap gradient. also worth writing down that i wanna think
about tying this in with lore as like, this is the progentitors' interface for designing one of these asteroids, and we
could potentially show like alien glyphs in the user interface or something that hints this is another culture's. OH and
we should potentially think ahead to how map editing might work on cube worlds."

- **Top-down view with an elevation heatmap toggle** (a feature to build): a straight-down view of the whole map; the
  toggle colours ground by height on the standard heatmap gradient. It belongs in checkpoint 1a's viewer if cheap
  (height is per column; the renderer already draws a top-down camera), else checkpoint 3.
- **Lore framing (an idea to keep, not a decision):** the editor is the progenitors' interface for designing an asteroid
  (the Core's makers; `setting-asteroid-belt` memory), with alien glyphs in the UI hinting at another culture. The look
  stays Wrysk's; nothing is built for it yet. Keep UI text and icons swappable so a glyph layer can come later.
- **Cube worlds, thinking ahead** (see §14).

**Look calls (2026-10-25).** On the panel sheets (art/gen/runs/map-editor-3-ui-2026-10-24/), asked to take the
heatmap in the game's palette instead of the rainbow, to show developer text only in dev mode and keep Rebuild an
ordinary button, and to leave undo without a Cancel, Wrysk: "sure go ahead". The heatmap runs mid violet → cyan →
magenta → warm accent (this replaces "the standard heatmap gradient" he asked for on 10-24); the dev lines show on the dev key (backquote; F4 until 2026-11-26, no F keys).

## 1. What exists to build on

| Piece | Where | What the editor takes from it |
|---|---|---|
| Title hub | `game/ui/pause_menu.gd:12` (`ITEMS`), `:39-60` (`open(has_world)`); `game/main.gd:451-474` (`_on_menu`), `:476` (`open_picker`) | One more item, "Map editor", and one more `match` arm. |
| New world picker | `game/ui/new_world.gd`: catalog and presets `:145-175`, `spec()` `:342-372`, `generate()` `:379-402`, torus rule `square_wraps()` `:237-243`, size cap `:252-263`; sizes in `game/data/catalog.json` | Size, preset and seed choices for Generate; the card pattern for a "Saved maps" source. |
| Save slots | `game/ui/saves.gd:1-60` (staged replace, `thumb.png`), `game/ui/save_slots.gd` | The staged-write and thumbnail pattern under a separate maps root. |
| Session API | `game/README.md:229-280`; binding `crates/cubarium-godot/src/lib.rs:141-417` (`edit_send`/`take_reply`, non-blocking, `:329-355`) | Candidates, promote, founding progress, edits, load/save, pause/step. |
| Session loop | `crates/cubarium-session/src/session.rs`: `edit` `:1849-1873` (world and colony edits at command points, also while paused), `install_at` `:1881-1919` (inherits the previous run's pause state `:1882-1885`; opens a closed outlet `:1892`) | The editor's world lives in this loop. Installation needs an explicit editor mode (§7). |
| Founding | `crates/cubarium-voxel-sim/src/found.rs`: `structural_refusal` `:292`, `water_refusal` `:315`, `founding_loop` `:349` (settle then `pre_roll_poured` `:419`/`:423`), `found_terrain` `:838`, `place_settled` `:884` (each try starts from **fresh layers**, `:915`); session side `crates/cubarium-session/src/founding.rs` (`found_picked`, phase labels `:61-72`) | The pieces P is cut from (§2). Its checks are the live checks' source (§5). |
| Habitat | `crates/cubarium-voxel-sim/src/habitat.rs`: `PreRoll` `:114-122`, `settle_direct` `:661`, `pre_roll_poured` `:681`, `accept` `:2476`, `found_packs` `:2835` (chooses each pack's den itself) | Auto placement and acceptance. |
| World construction | `crates/cubarium-voxel/src/world.rs`: `new_reporting` `:1693-1779` (charges aquifer and atmosphere `:1743-1752` *before* hydrate `:1762`; weather and active sets `:1769-1776`); `World::empty` `:1783` (also charges them `:1826-1835`) | Neither is a dry constructor today (§2). |
| Water | `hydrate.rs` (not idempotent: aquifer `+=` at `:569`; fills raised lakes itself `:481-489`); `poured.rs:109` `pour` (primes a spring even with `rain = false`, doc `:104-108`); `water.rs:2996-3040` (spring draws from aquifer above `reentry_floor_head_m`, or Core, or atmosphere above the stream floor); `Command::AddWater` `world.rs:73`; ledger `user_in` signed (`ledger.rs:9-12`) | The hose, the spring's finite supply, and the books (§3). |
| Terrain edits | `World::apply_batch` `world.rs:2203` (skips out-of-range z instead of wrapping, `:2206-2210`); `water::set_material` `water.rs:3449-3523` (keeps a cell's water, displaces the rest to the nearest void, books `displaced_out` only when nowhere; rebuilds the cell's soil column) | Every brush is a batch; live water survives edits (§3). |
| Placing life by hand | `crates/cubarium-voxel-sim/src/edit.rs:1163-1199` (`EditCommand`: place, remove, lift, move, set down, paint and clear cover, thin, populate a lineage in a region, pick); fauna checks `crates/cubarium-voxel-fauna/src/edit.rs:385-440`; `Group::New` founds a pack **with its den on the placed face** (`:26-31`, `new_pack` `:1052`); flora `place_plant` site check `crates/cubarium-voxel-flora/src/edit.rs:137-138` | Hand founding and den designation mostly exist. No game UI yet. |
| Life on changed terrain | Flora drops every stand whose support face went, on its next step (`crates/cubarium-voxel-flora/src/step.rs:569-600`) | Wrysk's call 4 is close to today's plant behaviour (§4). |
| Renderer | `crates/cubarium/src/sink/gpu/snapshot.rs:336-356` → `refresh_terrain` `:494` (patches changed cells when history allows); a whole picking-mask rebuild per terrain version in `Hosted::pack_snapshot` (`hosted.rs:1124-1134`); free camera and slice (`free_cam.rs`, `hosted.rs:2121`) | Viewing and picking. Per-edit cost is to be measured, not assumed (§10). |
| Brush pattern | `game/ui/colony/colony_brush.gd:1-18` | The map tools' stroke model. |
| Erosion | `crates/cubarium-voxel/src/erosion.rs:50` (`erode`, loop `:101-208`; no mask parameter; sediment moves between columns; repose `:430-462`), on a real-valued `Heightfield` (`generate.rs:469-501`) | The restricted erode tool (§9). |
| Headless | `cubarium-world found|advance` (`game/README.md:196-227`) | Map operations get CLI verbs as each lands. |
| World saves | `snapshot.rs:64-71` (world `SCHEMA` 29), `store.rs:217-222` (other schemas listed but refused) | Why a map is not a world save (§6). |

Measured founding at 512² (FOUNDING-FAST-D, seed 1, `runs/founding-fast-d-2026-10-23/512/`):
38.9 s in all. `landform` 14.4 s, `hydrate` 1.36 s, settle 2.1 s, pour 0.56 s, structural gate
1.74 s (of it the dark-food gate 1.69 s, walk 0.02 s, terrain food 0.03 s), lake gate 0.10 s,
placement 18.3 s (animals 10.7 s, of which one lineage 6.5 s; land and sky 2.6 s; producers
2.0 s), acceptance 2.3 s.

## 2. Real stage boundaries

Astra is right that today's code has no such stages (review §1). A "terrain only" world built by
stopping before `hydrate` still holds a charged aquifer and atmosphere (`world.rs:1743-1752`), and
`found_terrain` settles and pours again before it places (`found.rs:413-423`). The plan makes three
real operations and rebuilds New world founding as their composition.

| Stage | Operation (new) | Holds after it | Cost at 512² |
|---|---|---|---|
| **T: dry terrain** | `World::dry(config, material, declarations)`: every water store zero (free, pore, aquifer, reservoir, atmosphere, cloud), soil buckets, weather, ledger and active sets built as `new_reporting` builds them. Generators run `landform` into it. A blank is a dry flat slab. Declarations (lake datum or outlet, drain, spring cell, raised lakes) are validated on the terrain. | Material grid, size, voxel size, topology, declarations, provenance. | Generators as today (terrarium 14.4 s; blanks ms). |
| **W: prepare water once** | `prepare_water(&mut dry, water_inputs) -> WaterPrepared`: aquifer and atmosphere charge, `hydrate` (which fills raised lakes itself; the wrapper never fills them again), the direct settle (`founding.settle_ticks`, not a hard 40), the opening pour. Returns the `PreRoll` (support sites, wettest faces) and a **water revision**. Refuses a world that is not dry. | Live water, ready to run. | About 4 s (hydrate 1.36 + settle 2.1 + pour 0.56). |
| **P: place life** | `place_life(&world, &WaterPrepared, intent, counts, tries)`: placement tries on clones of the prepared world, **no settle, no pour**. On live water that has moved since W, the `PreRoll` is rebuilt read-only from standing water (`PreRoll::from_standing`): `pour(rain = false)` is not read-only, because it primes a spring (`poured.rs:104-108`). | Plants and animals, frozen into authored population intent (§4). | Placement 18.3 s plus acceptance 2.3 s, until route maps speed up. |

New world founding becomes `dry → prepare_water → place_life`, same results as today's direct
founding within its existing tolerances. The candidate gate's own 40-tick clone settle
(`found.rs:25`) stays as it is for drawn candidates.

**Revisions, not "stage reached".** The editor keeps three counters, each a content digest when
saved: terrain `T#` (materials, size, voxel size, topology), water intent `W#` (§3), population
intent `P#` (§4). Derived things are keyed by the inputs they used: prepared water by `T#` and
`W#`; feasibility results by `T#`, water revision and `P#`; a populated cache by all three plus a
derivation version. Nothing stale is presented as current.

**Mechanism checks** (each short): total water is zero at T; two `prepare_water` calls on the same
T give the same water within tolerance; `place_life` does not change total water or add rain.

## 3. Live water in the editor

Wrysk's call 3 makes water live. After W the editor runs the real water sim on the map. Life does
not run (§7), so a tick is water and weather only.

**Controls** (function only; where they sit is Wrysk's):
- **Run / pause** water. Paused by default on open. The existing pause and step drive it.
- **Hose**: press and hold on a cell; each tick of the stroke pours a set rate into that cell's
  void with `Command::AddWater` (`world.rs:73`), booked as `user_in`. This is an explicit authoring
  addition to the world's water total. The editor shows the running total on screen: world water
  and the authored net addition since the map was made.
- **Drain**: the hose reversed. Needs a new `Command::RemoveWater { x, y, z, volume_m3 }` that
  takes free water out of a cell, capped by what is there, booked as negative `user_in` (the
  `ChargeAquifer` withdrawal convention). Small and new.
- **Spring source**: pick a cell and a rate. The map names its **finite supply**: the aquifer above
  a reserve head (`reentry_from_aquifer`, `reentry_floor_head_m`), the Core, or the atmosphere above
  the stream floor (`water.rs:2996-3040`). The panel shows the supply left. A spring moves water
  between stores; it never makes water. A rate with no supply left delivers nothing, and the panel
  says so.
- **Water table / lake level / raised lake**: declarations, validated by name
  (`declare_raised_lake`, `world.rs:1909`). Changing one changes `W#` and offers Rebuild water.
- **Rebuild water**: `prepare_water` on a dry copy from the water intent, swapped in only on success.

**Water intent** (what `W#` covers): initial inventory by pool, climate inputs, declarations,
springs with their supply and floors, outlet, and the authored net addition. Rebuild uses the
initial inventory **plus** the authored net, so rebuilding keeps the total the hose made, though not
where it was poured.

**Books.** After every authoring action and on save, check total-before + authored change =
total-after, and the residual. `displaced_out` above zero is listed as a check error (an edit left
water nowhere to go). A spring, a run of ticks or Rebuild never changes the total except by
authored amounts (review §2).

**What a terrain edit does to live water.** It goes through `apply_batch`, so each changed cell
keeps the water it held where it fits, the rest moves to the nearest void, and the next ticks let
it flow (`water.rs:3449-3523`). Raising ground under a lake pushes the lake out; digging a hole fills
it as the sim runs. A declaration whose cell or bowl the edit broke is listed invalid (review §6).

**Whole-map replacements** (regenerate, a new blank, whole-map erode) fade the water and offer
Rebuild. Pushing a lake's worth of water through a whole new surface has no meaning to keep. That is
my recommendation (decision 1).

**Fallback and the measurement that decides it.** Checkpoint 2 measures, at 512² on the editor's
own path: ms per water tick quiet, during a hose stroke and after a lake is pushed; a typical brush
stroke (radius 8 columns) applied to wet terrain, end to end to the picture; and the renderer's water
refresh. Proposed bar: live stays live if a quiet tick is ≤ 20 ms and a wet stroke is ≤ 50 ms end
to end. If not, the fallback is Wrysk's: a terrain edit fades the water (shown, not simulated) and
the Rebuild button re-prepares it. The fallback can apply to brushes only, with run/pause and the
hose still live on unchanged terrain.

## 4. Population intent

Wrysk's call 1: automatic Populate is optional; hand edits before or after; automatic fills around
hand placements and flags problems; den designation first.

**Modes**, saved in the map: `none`, `automatic`, `authored`. Automatic is a button that writes
into authored intent, not a separate store.

**Authored intent** is the source of truth:
- Each entity has a **stable editor ID**, never a runtime ID (runtime IDs differ between foundings,
  `crates/cubarium-voxel-sim/src/edit.rs:837-875`, `:1176-1184`). Each carries its full placement: kind, lineage or species,
  stage, face or point, heading, fullness, group (by editor pack ID).
- **Pack dens** are entries of their own: lineage, den face, editor pack ID. Members join by editor
  pack ID. Today's `Group::New` already founds a pack with its den on the placed face
  (`crates/cubarium-voxel-fauna/src/edit.rs:26-31`), so placing a den is a placement with that group.
- **Cover** intent: painted and cleared regions by species and amount.
- **Removals and moves** are just edits to this list. Nothing is replayed as runtime commands.

**Automatic around constraints.** Press Populate and `place_life` runs with the authored entities
fixed. It places only the remaining counts, reserves the authored faces, and, for a lineage with a
designated den, uses that den instead of choosing one. This is new plumbing: today each placement
try starts from fresh layers (`found.rs:915`) and `found_packs` picks every den itself
(`habitat.rs:2835`). The result is frozen into authored intent with new editor IDs, so later hand
edits change it like any other. This is Astra's "freeze" option (review §4), chosen over durable
overrides because it is simpler and loses nothing.

**Re-applying intent** (after Rebuild water, on New world, on load): every entry goes through the
real placement checks (`place_body`, `place_plant`). Refusals are listed with the reason and kept in
the intent for repair, never dropped on save.

**Terrain edits and life (Wrysk's call 4).** A terrain edit **removes** the plants and animals
standing on the cells it changes, and the check list names each one ("brush removed 3 spirepines,
1 frondgrazer"). Plants already do this on their next step (`step.rs:569-600`); the editor does it
at once for both layers and updates the intent.

**Carrying life with the terrain** is optional and only worth it where easy. It is easy for
column-shift brushes (raise, lower, flatten): each changed column has one height change, so its
stands and bodies move by that delta through the existing move ops, and any move the checks refuse
falls back to removal. It is not easy for erode, paint or regenerate. Recommend: delete first; add
carry for column-shift brushes in checkpoint 3 only if the move ops prove clean.

## 5. Live founding checks

Wrysk's calls 1 and 2: checks run as you place, all async, quick and background tiers, a "Run
checks" button with progress.

**Two separate questions** (review §3):
- **Map validity**: the file and world are sound: sizes, codes, declarations valid on the
  terrain, books closed. Load, save and edit never refuse a valid map for ecological reasons.
- **Founding feasibility**: would this ecosystem found here with these counts. Information, never a
  gate on editing or saving. A flat blank is valid and may not found the default ecosystem.

**All async.** Checks never run in the session's command loop. A check worker takes a frozen
clone of the world (cheap: material is an `Arc`) with its revisions, runs, and posts results tagged
with those revisions. A result whose revisions moved is dropped or shown as "out of date". Cancel
uses the founding watcher's `go_on` (`habitat.rs:536-549`).

| Tier | Check | Source | Cost at 512² |
|---|---|---|---|
| Quick, per placement | Body fits: stage, fullness, stance, headroom, egg site, rider host | `fauna/src/edit.rs:385-440` | ms |
| Quick | Plant site suits the species and stage | `flora/src/edit.rs:137` | ms |
| Quick | Den face dry with headroom; in the lineage's founding component and near a prey component | `habitat.rs:2835-2900`, using the cached route data below | ms once cached |
| Quick | Declaration valid on current terrain; books closed; `displaced_out` zero | `raised.rs`, ledger | ms |
| Quick | Lake and pool sizes against the recipe's bar | `water_refusal` `found.rs:315` | 0.10 s |
| Background | Walk route round the world | `walk_gate` | 0.02 s |
| Background | Dark food habitat (if capgnawers are wanted) | `dark_food_gate` | 1.69 s |
| Background | Terrain food potential per lineage | `terrain_food_refusal` | 0.03 s |
| Background | Per-lineage route graph and founding faces (feeds the quick den and body checks) | `founding_faces` (`encounter.rs:2899`), route maps | 0.3–2.7 s per lineage |
| Background | Acceptance: every lineage placed, each component fed | `accept` `habitat.rs:2476`, `food_capacity_refusal` | 2.3 s |

The quick tier runs on every placement. The background tier starts by itself a moment after
editing stops (debounced), and "Run checks" starts it at once, with a progress bar in the founding
progress style (phase labels and a bar, `founding.rs:61-72`) and a cancel.

**What the list shows**, grouped:
- **Errors**: things that break the map or a placement (refused placement and why, invalid
  declaration, water displaced to nowhere, a populated cache that no longer matches).
- **Expectations**: what founding would say (a lineage short of food in component 4, no dark habitat
  for capgnawers, lake under the recipe's bar). Phrased as predictions, not refusals.
- **Removed by edits**: life a terrain edit deleted (§4).

Each row names its check, its revision and, where it has one, the place to fly the camera to.

## 6. The map file

**A map is its terrain and its intent.** One directory per map under `user://maps/<name>/`,
written by staged replace as saves are.

| File | Holds |
|---|---|
| `map.json` | `format` and required capabilities; dimensions, `voxel_m`, topology (ring or torus); material encoding and the file's axis order; declarations; **resolved** water, climate and material inputs as named values (no config path is needed to read it); the hydrology policy hydrate needs, made explicit instead of read from the generator kind (`hydrate.rs:456-461`, `:550-554`); population mode and authored intent with editor IDs and seeds; revisions and digests (`T#`, `W#`, `P#`, a digest of `terrain.bin`); optional provenance (generator, seed, config path and hash, edit log). |
| `terrain.bin` | Material codes, compressed, in **world order** (`index = (y·depth + z)·width + x`, `config.rs:619-626`). Not the chunk view's order. |
| `water.bin` (optional) | The live water distribution: sparse free and pore water by cell, plus aquifer, reservoir, atmosphere and cloud. Tied to `T#` and `W#`. On a mismatch or a read failure it is ignored and W rebuilt from intent, keeping the total. |
| `thumb.png` | The editor's picture. |
| `populated/` (optional, checkpoint 4) | A normal world save, keyed by all revisions plus a derivation version. Started only when every key matches. Never the only copy of anything authored. |

**Validation on load:** format and capabilities; decompressed size bounded by the declared cell
count; every material code known; coordinates in range and finite numbers; digest of `terrain.bin`
matches. An unknown optional field is ignored. An unknown required capability (a water source, a
population op) is refused by name, never dropped and saved away.

**Compatibility promise** (a proposal, stronger than the 2026-10-22 save rule, which covers the
entity-state codec, `statecodec.rs:5-36`): authored geometry and intent keep loading across
releases; a change in what a code, unit, topology, placement or water input means bumps `format`
with a converter. The promise is that the *document* loads, not that future water and ecology
reproduce the identical world.

**The seed is a note.** The saved grid is authoritative from the moment a map is made.
"Regenerate from provenance" is its own action and replaces the terrain.

**New world loading a map:**
1. A "Saved maps" source lists `map.json` and `thumb.png` without reading terrain.
2. Picking one builds `World::dry` from the file, then `prepare_water` (or installs `water.bin` when
   it matches), then shows a card with the feasibility list as information.
3. Founding runs `place_life` with the map's intent: `none` founds nothing, `authored` places its
   list, `automatic` runs Populate. Refusals and rejections are reported by name; Wrysk can found
   anyway, revise counts, or go back.
4. The source map is never overwritten. The new world gets its own home and autosave.

## 7. Session lifecycle and undo

**Editor install.** A new `install_editor` installs the map atomically: life paused, water paused
until Run, no autosave home, the outlet as the map's intent says (not the forced open of
`session.rs:1892`). Continue, Save and gameplay actions do not treat an editor map as a living world.
Opening from New world makes a separate world instance.

**Undo.** Each authoring action captures an owned transaction before it applies: changed materials
(old and new), declaration changes, intent changes, the authored water change, and for erosion any
carried residual. Undo restores those inputs. The terrain diff ring (`edit_log.rs`, 32 768 entries,
evicts during commit, `:264-288`) is not used: any large brush can exceed it. History is bounded by
memory; a large operation stores a compressed terrain snapshot instead of a diff.

**Undo with live water.** Restoring terrain does not reverse where water flowed. An undone terrain
edit goes back through `apply_batch` like any edit, so water is carried, not reset. An undone hose or
drain stroke removes or adds back its authored volume. The checks list notes "water may differ from
before the undone edit." Exact water undo would mean snapshotting water per action; that is not
proposed.

## 8. Tools

| Tool | Session edit (a new `{"map": …}` family) | What changes | Expected latency at 512² |
|---|---|---|---|
| Blank (flat) | `{op: "blank", kind: "flat", height}` | New T; water fades | ms |
| Generate | `{op: "generate", preset, seed}` through the candidate machinery, dry | New T | Generator time (terrarium 14.4 s) |
| Raise / lower / flatten / smooth | `{op: "sculpt", kind, at, radius, step}` → one `apply_batch`, cells normalised with wrap helpers before batching (both seams, negative z, the corner) | T#; live water carried; life on changed cells removed | Edit ms; end-to-end to be measured (§10) |
| Paint material | `{op: "paint", material, at, radius, depth}` (soil and rock only) | T#; pore capacity; life on changed cells removed | ms |
| Hose / drain | `{op: "hose", at, rate}` per stroke tick | Authored water, W# | per tick |
| Spring | `{op: "spring", at, rate, supply}` | W# | ms; flow needs Run |
| Water table, raised lake | `{op: "water_table" | "raised_lake", …}` | W#, offers Rebuild | Rebuild ~4 s |
| Rebuild water | `{op: "rebuild_water"}` | Water from intent | ~4 s, in the background, swapped on success |
| Populate | `{op: "populate", counts}` | P# | ~20 s, in the background, with progress |
| Place / remove / move / den / cover | WORLD-EDIT ops, by editor ID | P# | ms plus quick checks |
| Erode (restricted, §9) | `{op: "erode", strength, region?}` | T#; water fades if whole-map | to be measured |
| Undo / redo | editor stack (§7) | restores inputs | ms (large ops: snapshot restore) |

Every long operation goes through `edit_send` and reports progress; `edit` waits at most 5 s
(`game/README.md:261`).

## 9. Erosion

Astra is right that a writeback mask is not conservative (review §7-§8): the solver moves sediment
between columns and has no mask (`erosion.rs:50-79`, `:157-205`, `:430-462`), and rounding real
heights back to voxels each press loses or creates volume.

**First tool: restricted surface erosion.**
- **Eligible cells only:** columns with one solid run from the floor to the surface, no built
  cells, no immutable floor rows. Columns with void under their top, and the supports of those
  columns' roofs, are **ineligible**, and the tool reports how many it left alone.
- **The mask is inside the solver:** a new mask argument stops incision, deposition and repose in
  ineligible columns, and **no material crosses** an eligible/ineligible boundary. A region erode
  uses the same rule at its edge; a region is never a little torus.
- **Quantization:** carry each column's fractional bedrock and sediment between presses in the
  editor (a residual field), commit whole voxels, and drop the residual on any manual edit of that
  column, on save and on undo past it. Conservation is checked on the **committed voxels**, rock
  turned to soil included.
- **Strata untouched:** only the top run's cells change; untouched strata keep their materials.

**Strength is measured before it is fixed** (Wrysk's default). Checkpoint 4 runs 1, 3, 10 and 30
iterations at 512² and reports visible change and full latency (extract, solve, commit, picture);
Wrysk then picks the default, or a slider. "Ten presses equal one generator run" is not promised.

Later, if wanted: erosion that routes beneath overhangs, or a generator-only erosion on the fields
before voxelization.

## 10. Speed

**Cheap now:** flat blank; `apply_batch` brushes (colony digs run live); declarations; hand
placement and its quick checks; viewing.

**Measured costs:** prepare water about 4 s; Populate about 20 s (route maps 5.2 s are the largest
piece); generator time as in §1.

**To measure, not assume** (review §10): for a local stroke and a whole-map operation, separately:
edit application (including the soil column rebuild per changed cell, `water.rs:3454-3498`),
snapshot copy (`refresh_terrain` already patches changed cells), packing and lighting, and the
picking-mask rebuild (`hosted.rs:1124-1134`). Plus the live water tick (§3).

**Generator speed** is generator work (the terrarium's replayed pass, `terrarium.rs:1285`, and the
eroded-field cache in the terrain speed plans). The editor inherits it.

## 11. Checkpoints

Each checkpoint gets an independent `test-author` pass (Opus, high) written from this plan, not from
the implementation. Pictures for Wrysk are headless (`scripts/hidden.sh`, never a window on their
screen). Sizes are rough line counts including tests.

### 1a: the mode, flat blank or generator, dry view, save and load

- **Packages:**
  - **MAP-CORE** (Codex, sol at high; well specified): `World::dry`, the flat blank, the map
    directory (`map.json` + `terrain.bin` in world order, digests, validation, staged write), CLI
    `cubarium-world map new|info`. About 600–900 lines.
  - **MAP-SESSION** (opus-medium): `install_editor` (atomic paused, no home, outlet by intent),
    `map_blank`, `map_generate` dry through the candidate machinery, `map_save`, `map_load`;
    binding. About 300–500 lines.
  - **MAP-UI-1** (opus-high: new UI): "Map editor" on the title hub, the editor screen with Blank /
    Generate, free camera, Save / Load under `user://maps`. Built from neon components, in the layout
    Wrysk picks from the mockups. About 500–800 lines GDScript/tscn.
- **Risks:** a world with zero water in every store installed in the loop and renderer (weather
  and the closed budget with an empty atmosphere); the autosave home must not attach; generators
  that assume a wet world after landform.
- **Independent tests:** total water zero after `World::dry`; map round trip keeps the material
  grid and the digest; an asymmetric non-cubic grid round-trips, so an axis swap shows; an unknown
  optional field loads, an unknown required capability is refused by name; a corrupt or oversize
  `terrain.bin` is refused; an editor install is paused with no home.
- **What Wrysk sees:** "Map editor" on the main screen; pick Flat or a generator, size and seed; fly
  over a dry map; save it by name; load it back.

### 1b: New world loads saved maps

- **Packages:**
  - **WATER-SPLIT** (opus-high: judgment-dense, it changes founding): `prepare_water` and
    `place_life` cut out of `founding_loop`, New world founding recomposed from them,
    `PreRoll::from_standing`. About 400–700 lines.
  - **MAP-NEWWORLD** (opus-medium, Godot and session): "Saved maps" source in the picker, a card
    from `map.json` and `thumb.png`, founding from the map with refusals by name. About 300–500 lines.
- **Risks:** the recomposed founding drifting from today's results; the candidate gate's clone
  settle versus the direct settle.
- **Independent tests:** recomposed founding matches today's on the same terrain within existing
  tolerances (no pinned hashes); `place_life` adds no water and no rain; listing maps reads no
  terrain; founding from a map never overwrites it; a map whose founders are refused reports why.
- **What Wrysk sees:** the saved map among New world's cards; found a world on it.

### 2: live water and automatic Populate in the editor

- **Packages:** Add water (prepare once) and Rebuild; run/pause; hose and `RemoveWater` drain;
  spring with named supply; water table and raised lake tools; books shown on screen; `water.bin`;
  the cost measurement of §3 (one labd job); automatic Populate frozen into authored intent with
  editor IDs; the check worker with the quick and background tiers and "Run checks".
  Sim side opus-high (water accounting and async checks are judgment-dense); UI opus-high.
- **Risks:** live water cost at 512² (the fallback is ready); check worker results racing edits;
  hydrate's non-idempotence if any path calls it on a wet world.
- **Independent tests:** hose and drain change the total by exactly the authored amount; a spring
  with an empty supply delivers nothing; Rebuild keeps the total including authored water; a check
  result tagged with old revisions is not shown as current; Populate on live water adds no water.
- **What Wrysk sees:** pour a lake with the hose and watch it flow; place a spring and see its
  supply count down; press Populate and watch the progress; the check list fill in.

### 3: brushes, undo, hand founding and live checks

- **Packages:** raise, lower, flatten, smooth and paint brushes on the colony brush model, with
  wrap-normalised cells; owned undo transactions; life removal on changed cells with the list;
  hand placement, removal, move, cover, and den designation, all by editor ID; automatic fill around
  authored constraints (fixed entities, designated dens); quick checks on every placement; optional
  carry for column-shift brushes. Sim side opus-high; UI opus-high.
- **Risks:** undo memory on large strokes; `found_packs` taking a fixed den; refused authored
  entries on re-apply.
- **Independent tests:** a brush crossing both torus seams and the corner touches each cell once;
  undo restores the materials and intent exactly; a terrain edit removes the life on its cells and
  lists it; Populate around a designated den keeps that den; a refused authored entry survives save
  and load.
- **What Wrysk sees:** sculpt a hillside under a running lake; designate a den; place a few animals
  and see errors and expectations appear as they go; press Populate and see it fill around them.

### 4: restricted erosion, richer water tools, populated cache

- **Packages:** the solver mask and boundary rule, residual carry, eligibility report, whole-map
  then region erode (opus-high); the strength measurement as a labd job with MP4s; the populated
  cache keyed by all revisions; bowl and gentle-noise blanks.
- **Risks:** shallow cavities and arch supports; conservation through rounding.
- **Independent tests:** zero iterations is the identity; committed voxel volume is conserved;
  ineligible columns are untouched and nothing crosses their boundary; a region does not wrap
  inside itself; a cache with any changed key is not started.
- **What Wrysk sees:** MP4s side by side of 1, 3, 10 and 30 iterations, to pick the default.

### Later

Features (arch, hall, undercut) once terrain-stack merges; live generator sliders on 2.5D fields;
player-facing polish and a map browser; 1024² editing once speed work lands.

## 12. Where this plan departs from Astra's review

- **Water is authoritative in the editor, not a discarded preview** (review §2, §6, decision 2).
  Wrysk chose live water (call 3), so the poured distribution is authored content. The plan saves it
  as an optional `water.bin` tied to `T#`/`W#`. Astra's rule that derived water is never the
  authority still holds for the *quantities*: on any mismatch the map rebuilds from intent and keeps
  the total.
- **Freeze, not overrides,** for edited automatic populations (review §4 offered both). Simpler,
  and every entity then has one representation.
- **Undo on live water is approximate** (review §9 asks for owned transactions; the plan has them
  for inputs). Water flow is not reversed; snapshotting water per action costs too much for what it
  buys.
- Everything else in the review checked out against the code at the cited lines, and is adopted.
  One addition: `pour` with `rain = false` still primes a spring (`poured.rs:104-108`), so P on live
  water needs a read-only flood map.

## 13. Decisions for Wrysk

Brought one at a time. The layout is decided (§0).

1. **Whole-map replacements on live water** (regenerate, new blank, whole-map erode): fade the
   water and offer Rebuild, or push the old water through the new surface. Recommend fade and
   Rebuild.
2. **The live-water bar**: keep live if a quiet tick is ≤ 20 ms and a wet stroke ≤ 50 ms end to end
   at 512²; else the fade fallback for brushes. Recommend these numbers, revisited with checkpoint
   2's measurement.
3. **Carrying life with column-shift brushes**: delete only, or carry where the move ops allow.
   Recommend delete first, carry in checkpoint 3 if it proves clean.

## 14. Thinking ahead: map editing on cube worlds

Not planned work; notes so the first checkpoints don't close the door. A **cube world** is the cube asteroid discussed
on 2026-10-23 (`spherical-worlds-idea` memory): **six flat square faces**, voxels stay true cubes and each face is a
normal grid, gravity points into each face, and the edges where faces meet are ridges you walk over onto the next face.
Wrysk then: "yah maybe its a cube asteroid lol."

- Today's voxel world has two shapes, `Topology::Ring` (the strip) and `Topology::Torus` (square worlds)
  (`crates/cubarium-voxel/src/config.rs:16-23`; the doc says a new shape is "one more variant"). The LED cube's
  face-crossing geometry (`crates/cubarium-surface/src/geometry.rs:101-108`, `Topology::Cube`, charts per face) is prior
  art for the edge maps, though that display has five faces and a cube world has six.
- **The map file** names its shape explicitly (§6), so a cube world is a new value, not a new format: six face grids (or
  one grid with a face index), each face's "up" its own outward normal, and the digest covers the shape.
- **Brushes and tools** already normalise coordinates through the shared wrap helpers at seams (§8). On a cube, a stroke
  crossing an edge continues on the neighbouring face through the edge map, turning with "down".
- **Views:** the free camera orbits the whole asteroid; the top-down heatmap becomes one view per face plus an unfolded
  net of all six, heights measured from each face's own ground.
- **Water, erosion and walking** cross edges with gravity changing direction; the sim needs a cube topology first. That is
  the large item and belongs to whoever builds cube worlds, not to the editor.
