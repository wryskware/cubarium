---
design_status: exploration
last_reviewed: 2026-10-24
decision_refs: []
---

# Map Editor: a plan

Wrysk asked for this on 2026-10-24. He wants a terrain/map viewer that grows into an editor. It
should be its own mode off the main screen, separate from New world. It should offer generation
and blanks, three separate steps ("generate terrain only", "add water", "populate world"), tools
like "erode" (one unit of erosion), add water and add a spring, and save/load. New world should be
able to load saved maps. Generated terrain stays the main path: "i dont wanna design every
asteroid, cube world by hand. maybe edit some. or give players the option too."

This is a plan, not a decision. Where it proposes a flow or where controls go, those are options.
**The look and layout of every screen are Wrysk's** (D-0006 and his standing rule on art and UI
direction). Nothing here picks one.

An earlier exploration already pointed this way. It said generated and authored terrain should
produce the same voxel and material representation, and that undo belongs to an editing or
paused-preview state, never to a living world
(`design/terrain-and-ecosystem-proposal-2026-09-16.md:613-621`). That was exploration, not
canon. This plan keeps both ideas.

## 1. What exists to build on

| Piece | Where | What the editor takes from it |
|---|---|---|
| Title hub | `game/ui/pause_menu.gd:12` (`ITEMS`), `:39-60` (`open(has_world)`: a startup hub with Continue, Load, New world, Settings, Quit); `game/main.gd:451-474` (`_on_menu`), `:476` (`open_picker`) | One more item, "Map editor", and one more `match` arm. Each item is a `NeonButton` named after its id in `pause_menu.tscn`. |
| New world picker | `game/ui/new_world.gd`: catalog and presets `:145-175`, `spec()` `:342-372`, `generate()` `:379-402`, water slider `:289-340`, torus rule `square_wraps()` `:237-243`, size limits `:252-263`; sizes in `game/data/catalog.json` | The size, preset and seed choices and the `spec` dictionary are what the editor's Generate needs. Terrain cards (`terrain_card.tscn`) and the large view are the pattern for a "Saved maps" source. |
| Save slots | `game/ui/saves.gd:1-60` (slot dirs under `user://saves`, staged replace, `thumb.png`), `game/ui/save_slots.gd` | The same staged-write and thumbnail pattern, under a separate maps root. |
| Session API | `game/README.md:229-280`; binding `crates/cubarium-godot/src/lib.rs:141-417` | `generate_candidates`, `candidate_ref`, `promote`, `founding()`, `edit`, `edit_send`/`take_reply` (non-blocking, `:329-355`), `load`/`save`, `pause`/`step`. |
| Session internals | `crates/cubarium-session/src/session.rs`: `Prepared` `:101-107`, `generate_candidates_seeded` `:595`, `promote_into` `:718-807`, `install` `:859`, the loop's `edit` `:1850-1873` (world edits and colony edits, applied at command points, also while paused), `prepare_new` `:1325`, `prepare_loaded` `:1354` | A map in the editor can be an installed, **paused**, bare world. Edits then go through the loop that already exists, and the renderer sees them the way it sees colony digs. |
| Terrain-first founding | `crates/cubarium-session/src/founding.rs`: `terrain_candidate` `:121-139`, `found_picked` `:200-270`, phase labels `:61-72` | New world founding from a map is `found_picked` on the map's terrain, unchanged. |
| Draw and found | `crates/cubarium-voxel-sim/src/found.rs`: `draw_terrain` `:675-807` (generate, then a 40-tick settle on a clone, `GATE_SETTLE_TICKS` `:25`, then feasibility), `found_terrain` `:838`, `place_settled` `:884-959`, `founding_loop` `:349` | The populate stage is `found_terrain` (direct settle, pour, placement) followed by `create::populate` (`crates/cubarium-session/src/create.rs:143`). |
| World construction | `crates/cubarium-voxel/src/world.rs:1694-1779`: `landform` `:1740`, then `soil_build` `:1742`, raised-lake validation, `hydrate` `:1762-1767`, weather, active sets. `World::empty` `:1783` (one bedrock row). | The terrain/water split point is `:1762`, inside `new_reporting`. |
| Generators | `crates/cubarium-voxel/src/terrarium.rs` (the bar Wrysk measures against), `generate.rs` (staged recipe), `terrain_plan/` (scarp, ridge, massif, crater: test-only looks), branch `terrain-stack`'s `terrain_stack/{compose,stack,erode,carve}.rs` (stacked masses, round 2 under review) | Generate in the editor is just these, through the presets query. |
| Water | `hydrate.rs:405-417` (`hydrate`: raises each store *to* its target and never lowers it; the lake keys off `lake_datum_y` or the outlet, `:453`); `poured.rs:43-51,73` (direct pre-roll, the default), `pour` `:109`; `habitat.rs:647-705` (`pre_roll_watched`, `settle_direct`, `pre_roll_poured`); `raised.rs:1-50` and `World::declare_raised_lake` `world.rs:1909`; `set_outlet_cell` `:1891`, `set_spring_cell` `:1926` | Add water is `hydrate` plus raised-lake fills plus the direct settle and pour. A spring is `set_spring_cell` plus a rate. |
| Erosion | `crates/cubarium-voxel/src/erosion.rs:50` (`erode`), the iteration loop `:101-208`; it works on a 2D `Heightfield` (`generate.rs:469-499`: bedrock, sediment, hardness), never on voxels. Callers: `terrarium.rs:1964`, `generate.rs:628`, `terrain_plan/finish.rs:155`, `terrain_stack/erode.rs`. `Erosion::DEFAULT` runs 100 iterations (`recipe.rs:237`). | The solver for "erode one unit". The editor has to build the heightfield from voxels and write it back (§5). |
| Terrain edits | `World::apply_batch` `world.rs:2203` (TERRAIN-EDITS: one version per batch, water carried as `SetMaterial` does, `:79-87`); `edit_log.rs` (diff ring, `TERRAIN_LOG_CAP` 32 768 at `:44`); `Command::AddWater` `world.rs:73` | Every brush is one `apply_batch`. Undo can read the batch's old → new diff. |
| Placing life by hand | `crates/cubarium-voxel-sim/src/edit.rs:1166-1199` (WORLD-EDIT: place, remove, lift and move plants and animals; paint and clear plant cover; thin; populate a lineage in a region; `At::Face` / `Column` / `Point`, wrapped `Region` `:47-60`) | "Do founding myself" mostly exists at the session level. It has no game UI yet (no `place_animal` in `game/`). |
| Renderer | `crates/cubarium/src/sink/gpu/hosted.rs`: `show_static` `:1934` (candidate thumbnails), `pack_snapshot` `:1112-1140`; `sink/gpu/snapshot.rs:336` (the material copy is refreshed when `terrain_version` moves); free camera `free_cam.rs` (orbit, zoom, pan, the slice level `:139`; `Hosted::free_set_slice` `hosted.rs:2121`; slice keys `game/world/world_view.gd:689`); `free_pick` (cell, face, material: `game/README.md:303`) | Viewing and picking for every tool. The slice level shows under overhangs, which the editor will want. |
| Brush pattern | `game/ui/colony/colony_brush.gd:1-18` (press, stroke, frozen edit, `edit_send` and `take_reply`, nothing waits on the sim) | The map tools' stroke model. |
| Headless | `cubarium-world found|advance` (`game/README.md:196-227`) | Wrysk wants everything sim-side to work without Godot (memory, 2026-10-07). Map ops get a CLI too. |
| Saves | `snapshot.rs:71` (world `SCHEMA` 29, bumped often), `savedoc.rs` (configs as named fields), `store.rs:166-222` (`SaveMeta`; a save from other schemas is listed but refused) | Why a map file must not be a world save (§3). |

## 2. Three re-runnable stages

Today's code has no "terrain only" state. `World::new_reporting` always hydrates a landform that
has water (`world.rs:1762`). A picker candidate is terrain plus water, judged after a 40-tick settle
on a clone (`found.rs:675-807`). The plan splits that at the existing line.

| Stage | In today's code | What the map holds after it | Cost at 512² today |
|---|---|---|---|
| **T: terrain** | `generate::landform` and `Soil::build` (`world.rs:1740-1742`), i.e. `new_reporting` stopped before `hydrate`. A blank is `World::empty` grown into a slab. Includes the generator's **water declarations**: the lake datum or outlet, the lake drain, the spring cell, raised lakes. Generators name these with the terrain, before water (`raised.rs` module doc; `world.rs:1909`). | The material grid, size, voxel size and topology, the declarations, and the generator's provenance (preset, seed, config). No water, no life. | Terrarium landform 14.4 s; `terrain_plan` types 2.5–4 s (`design/7_Research/terrain-creative-astra-2026-10-23.md` §6). |
| **W: water** | `hydrate` with the map's water parameters (`hydrate.rs:417`), raised-lake fills, then the direct pre-roll: `settle_direct` (40 ticks) and `pour` (`habitat.rs:661-705`). | Free water, pore water, aquifer, atmosphere, weather. All of it is **derived** from T plus the water parameters. | hydrate 1.36 s (FF-D, `runs/founding-fast-d-2026-10-23/report.txt`), plus the 40-tick settle and the pour. |
| **P: populate** | Automatic: `found_terrain` placement tries on the settled world (`found.rs:838-959`), then `create::populate` (drivers). By hand: WORLD-EDIT placements (`edit.rs:1166`). Both can be mixed: auto first, then edits. | Plants and animals, plus the list of hand placements. | The whole founding is 38.9 s at 512² after FF-D (down from 222 s), terrain included. `route_map_on_graph` is still 5.2 s of it. |

**What an edit invalidates.** "Stale" means the later stage is kept but flagged, and its button
re-runs it.

| Edit | T | W | P |
|---|---|---|---|
| Terrain brush, erode, regenerate | changed | stale: re-derived from the new terrain (`hydrate` never lowers a store, `hydrate.rs:405-416`, so it re-runs from a dry world, not on top) | stale: auto placements are dropped, hand placements re-applied by face and any refused ones listed |
| Water parameters (table level, raised lake, spring, inventory) | — | changed | stale, as above |
| Hand placement | — | — | changed |
| Climate preset | — | stale (the atmosphere and the shower pour read it) | stale |

Re-running a stale stage costs the same as running it fresh, because every stage is a function of
the ones before it. That is the point of keeping W and P derived. The alternative is a live water
layer that carries edits (`SetMaterial` already moves water out of a filled cell,
`world.rs:79-87`), which is decision 2 in §8.

## 3. The map file

**A map is its terrain and its intent, never its simulated state.** One directory per map under
its own root (`user://maps/<name>/`, beside `user://saves`):

| File | Holds | Survives version changes because |
|---|---|---|
| `map.json` | `format`, size, `voxel_m`, topology (ring or torus), climate preset, stage reached (T, W or P), the declarations (lake datum or outlet, lake drain, spring and its rate, raised lakes, water table and inventory parameters), provenance (generator preset, seed, config path and a content hash of the file, `sets`, a short log of the edits made), hand placements | Named fields read over defaults, as `savedoc.rs` reads configs. An added field takes its default and an unknown one is ignored. |
| `terrain.bin` | The material grid, one byte per cell in the view's order (x fastest, then y, then z: `game/README.md:311-317`), compressed. 33.5 MB raw at 512×128×512; mostly runs, so it should compress hard (unmeasured). | Material codes are fixed bytes: 0 air, 1 bedrock, 2 rock, 3 soil, and 4–7 colony-built walls that a map can hold too. Only a change in what a code means bumps `format`, and that change ships with a converter, per the 2026-10-22 save rule. |
| `thumb.png` | The editor's picture | — |
| `populated/` (optional) | A normal world save at stage P, as a cache so a map can be started at once | It is a world save, so a schema bump refuses it. The map then re-derives W and P (about 40 s at 512²) and nothing is lost. |

**How it differs from a world save.** A world save (`store.rs:110-161`) is a running world:
postcard state behind world `SCHEMA` 29 (`snapshot.rs:71`), plus the flora and fauna layers, the
tick, weather and ledgers, all refused on another schema (`store.rs:217-222`). A map has no tick and
no state that runs. Water and life are rebuilt from the file. So a map made today still loads after
the next ten schema bumps. A world save does not, and it should not have to.

**Not the seed.** The provenance seed is a note, not the map. Generators change daily, so the
same preset and seed will not give the same terrain next week. The saved grid is authoritative.
"Regenerate from provenance" can still be a separate action.

**New world loading a map.**
1. A "Saved maps" source in the picker lists `map.json` and `thumb.png`, read without loading
   any terrain.
2. Picking one makes a candidate in the session from the file. That needs a new
   `World::from_terrain(config, material, declarations)`, `new_reporting` without `landform`.
   Today there is no constructor from a material grid, only `new`, `empty` and `load`. The
   candidate gets W re-derived and the usual feasibility check, so it shows as a card like a
   drawn terrain.
3. `promote` founds it through `found_picked` exactly as today. The terrain hash is unchanged
   (`world.rs:2098`), and hand placements are applied after the automatic ones.
4. A map saved at P with a loadable `populated/` cache can skip founding and install as a load.
   Its home and autosave then follow the normal world rules from that point.

**What the editor holds while editing.** The map is installed in the session as a bare, paused
world (`spec.empty`, `found_picked` with no founders), and the session's autosave home is not
attached. Edits go through the loop. The renderer follows `terrain_version` as it does for colony
digs. Optionally, unpausing becomes a "preview water" button that runs the real sim on a throwaway
copy.

## 4. Blanks and generation

**Sizes today:** the catalog's eight (`game/data/catalog.json`): 256×128×48 up to 640×128×96
rings, and `w512` (512×128×512, a torus by its config). There is also a custom size, capped at
2048×512×256 and 16 M cells (`new_world.gd:261`). One surprise: that cap refuses a custom
512×128×512, which is 33.5 M cells, so a 512² torus comes only from the catalog entry. The editor
should reuse the catalog and the same rule: a square custom size wraps both ways, `square_wraps()`
(`new_world.gd:237`).

**Topology.** A square map is a torus with no edges, free camera only (Wrysk, 2026-10-23). A strip
is a ring: x wraps and there is a back wall. Every brush and region must wrap on both axes on a
torus. WORLD-EDIT's `Region` already does (`edit.rs:47-60`), and the erosion solver wraps z when
`Heightfield::wrap_z` is set (`generate.rs:477`).

**Blank options (proposals):**
- **Flat**: rock to a chosen height under a soil skin. `World::empty` grown upward.
- **Bowl**: one broad depression, which gives a lake to start from.
- **Gentle noise**: low hills from one seeded field, the cheapest "something to erode".

Each blank takes milliseconds. Each is a starting surface, not a map type.

**Generation.** The same presets the picker offers come from the session's `presets` query:
terrarium, terrarium-small, small, default and wide on main, and terrain-stack's stacked masses once
it merges. Each has a seed and a reroll. "Generate terrain only" is stage T. Water and populate are
their own buttons. A generated map is frozen to voxels at its first edit, keeping its provenance
(decision 6).

## 5. Tools

**Erode one unit.** In the solver's terms, one **iteration** is: uniform model rain, a
priority-flood fill, routing down the filled surface, stream-power entrainment (sediment first,
then bedrock slowed by hardness), deposition, and repose relaxation (`erosion.rs:1-23`, loop
`:101-208`). Generators run 100 (`recipe.rs:237`). **Proposed unit: 10 iterations, a tenth of a
generator's run** (decision 3).
- Cost. Measured ceiling at 512²: the terrarium's `heightfield` scope takes 5.8 s exclusive for two
  calls of 100 iterations, which also contains other height work. That puts one iteration at
  ≤ 29 ms and a unit at ≤ 0.3 s. At 1024²: ≤ 140 ms per iteration and ≤ 1.4 s per unit
  (terrain-creative-opus §3.3). Both are serial: a heap flood and a full sort per iteration.
- The voxel round trip is new and is the real work. To read the map in, each column's top solid
  run becomes bedrock (rock and bedrock cells) plus sediment (soil above it). Hardness is one knob
  per material. Writing back rewrites only the top run's cells, as one `apply_batch`.
- Overhangs, arches and halls have no heightfield form. A column with void under its top run (more
  than a set depth) is masked as protected (decision 4). Without the mask, erosion would cut the
  top of an arch and dump sediment on it.
- A brush-region erode (a masked window) is cheaper and more editor-like. It comes next.

The table gives latencies at 512² and states which are guesses.

| Tool | Session edit it needs (new `{"map": …}` edit family beside world edits) | What re-runs | Expected latency at 512² |
|---|---|---|---|
| Erode, one unit (whole map, then brush region) | `{op: "erode", iterations, region?}` → extract, `erosion::erode`, write back | W and P go stale | ≤ 0.3 s solver, plus round trip and renderer refresh (unmeasured; slice 3 measures them). Sent with `edit_send`, because `edit` waits at most 5 s (`game/README.md:261`). |
| Add water: water table | `{op: "water_table", level_m}` → the lake datum and table head in the declarations, then re-derive W | W | About 1.4 s (hydrate) plus the settle and pour |
| Add water: raised lake | `{op: "raised_lake", at, level_y?, sealed, feed}` → `declare_raised_lake` (refusals by name: solid cell, level under the floor, under the table, `world.rs:1909`), then fill | W | Extent is a local flood: milliseconds to tens of ms (unmeasured); fill as part of W |
| Add a spring | `{op: "spring", at, rate_m3_per_s}` → `set_spring_cell` plus `Water.reentry_m3_per_s` (or a raised lake's `feed_m3_per_s`) | W (the pour traces the stream course from the spring, `poured.rs` module doc) | Same as W. Seeing it *flow* means running the sim (preview water). |
| Raise / lower (brush) | `{op: "raise"|"lower", at, radius, step}` → one `apply_batch` over the columns | W and P stale | ms for the edit. The renderer re-copies the whole material on each version change (`snapshot.rs:336`), about 33 MB at 512². That is fine per stroke and wrong per mouse sample, so strokes batch. |
| Smooth / flatten (brush) | Box filter on the region's column heights → `apply_batch` | W and P stale | ms |
| Paint material | `{op: "paint", material, at, radius, depth}` (soil ↔ rock; never the built walls) | W stale (pore capacity changes) | ms |
| Place feature (later) | Arch, hall, undercut or mass from terrain-stack's `carve.rs`/`compose.rs`, placed in a local frame | W and P stale | Depends on terrain-stack merging. Arches must be whole or extended, never dropped (Wrysk, 2026-10-24). |
| Hand placement | Existing WORLD-EDIT ops (`edit.rs:1166-1199`) | P only | ms |
| Undo / redo | The editor's own stack. Each terrain op keeps its batch's old → new diff (`edit_log.rs`), and the declarations are snapshotted. A whole-map erode keeps its own diff, because the ring holds 32 768 edits and a whole erode may exceed it. | The edited stage's later stages go stale | ms |

## 6. Speed

**Why generation takes as long as it does** (measured, terrain-creative-opus §3.3 and
terrain-creative-astra §6):
- At 512² the terrarium spends 14.4 s in `landform`: `heightfield` 5.8 s (mostly 100 serial
  erosion iterations), `finish` 4.7 s (tidy, unsupported removal, soil over the dense volume),
  `trough` 1.1 s, `groves` 1.2 s.
- `terrain_pass` runs twice, because the flood-width alignment replays the whole pass
  (`terrarium.rs:1285`), so about half of that time is a replay.
- At 1024² it is 64 s. Founding then adds water and placement: 38.9 s in total at 512² and 193 s
  at 1024² after FOUNDING-FAST-D.

**Cheap now:**
- Blanks.
- Brush edits through `apply_batch`; colony digs already run live.
- Raised-lake declarations.
- Hand placement.
- Re-deriving W at 512² (about 1.4 s plus the settle and pour).
- Viewing: the free camera and renderer already follow terrain versions.

**Needs work before the editor feels live:**
1. **The voxel ↔ heightfield round trip for erosion.** New code, needed by slice 3. Measure it at
   512².
2. **Terrain stage without water.** A small split of `new_reporting`, needed by slice 1.
3. **Whole-volume renderer refresh per edit** (`snapshot.rs:336`). Fine per stroke. Make it
   chunk-local from the edit log if strokes feel slow.
4. **Generation speed.** The fix for the replay and caching the eroded fields are in Astra's speed
   plan, items 1–3. Opus estimates 3–4 s at 512² on the new pipeline (unmeasured). This is
   generator work, not editor work, but the editor's Generate button inherits it.
5. **Placement**: `route_map_on_graph` is 5.2 s at 512² (FF-D), and the FF-profile plan's rank 2
   addresses it. Populate stays a "press and wait ~half a minute" step at 512² until then.
6. **Later: live generator sliders.** This is the World Creator style split in Opus §3.3: preview
   the 2.5D fields in about 50 ms, then commit to voxels in seconds. It follows the terrain-stack
   architecture. Astra cautions that erosion is not an independent pixel shader (§6 item 4), so
   GPU erosion is a measured experiment, not an assumption.

## 7. Slices

Each slice gets an independent `test-author` pass (Opus, high) written from this plan's rules, not
from the implementation. Each ends with headless pictures for Wrysk: `scripts/hidden.sh`, never a
window on his screen.

### Slice 1: the mode, blank or generate, view, save and load, New world reads maps

- **Packages.**
  - **M1 (Rust map core, opus-medium):** `World::terrain_only` (new_reporting stopped before
    hydrate) and `World::from_terrain`, the map directory format (read, write, `format`, unknown
    fields ignored), blanks (flat, bowl, gentle noise), and `cubarium-world map new|generate|info`.
    About 500–800 lines with tests.
  - **M2 (session and binding, opus-medium):** `map_blank`, `map_generate` (terrain only, through
    the candidate machinery), `map_save` and `map_load` (installed paused and bare, with no
    autosave home), and `candidate_from_map(path)` for the picker. Founding a map reuses
    `found_picked`. About 300–500 lines.
  - **G1 (Godot, opus-high: new UI):** a "Map editor" item on the title hub; the editor screen
    (Blank or Generate, the free camera over the map, Save and Load maps under `user://maps`); and
    a "Saved maps" source in New world. Built from the existing neon components. Layout options
    come to Wrysk first (decision 8). About 600–900 lines GDScript/tscn.
- **Risks:**
  - A world with no water installed in the loop and renderer. `World::empty` fixtures suggest it is
    fine; check it at 512².
  - The autosave home must not attach to an editor map.
  - The candidate machinery assumes a drawn seed. A map's seed is provenance only.
- **Independent tests:**
  - Map round trip keeps the terrain hash.
  - An unknown `map.json` field loads; a changed material meaning is refused by name.
  - `terrain_only` has the same terrain hash as `World::new` for the same config and seed.
  - Founding from a map keeps its terrain hash.
  - New world lists a map without loading its grid.
- **What he'd see:** "Map editor" on the main screen. Pick Flat or a generator, a size and a seed.
  Fly over a bare, dry map, save it by name, go to New world, see it among the cards, and found a
  world on it.

### Slice 2: add water as its own stage

- **Packages:** declarations in the map; W re-derived from a dry world; water table level, raised
  lake (click a bowl) and spring (click a cell, set a rate) tools; the stale flag; preview water
  (runs the sim on a copy, pausable). Maps save at W. M (opus-medium) plus G (opus-high).
- **Risks:**
  - A hand map has no lake datum, so `hydrate` falls back to catchment shares (`hydrate.rs:445-453`).
    The water-table tool must set the datum and drain.
  - On a terrarium map the generator's `water_level_m` shaped the lake bed itself
    (`terrarium.rs:2039`), so moving the table later is not the same as regenerating at that level.
    Say so in the tool.
- **Tests:**
  - Re-deriving W twice from the same T is the same water.
  - A raised lake is refused, by name, for each bad declaration.
  - Water books close (`total_residual`) after each re-derive.

### Slice 3: erode one unit, plus the brushes

- **Packages:** the voxel ↔ heightfield round trip with the overhang mask; `erode` whole map, then
  region; raise, lower, smooth and paint brushes in the colony brush pattern; undo and redo. M
  (opus-high: the round trip is judgment-dense) plus G (opus-high).
- **Risks:** erosion on stacked or arched maps (the mask must keep arches whole), latency at 1024²,
  and renderer refresh per stroke.
- **Tests:**
  - Erosion through the round trip conserves rock and soil volume within the solver's own books.
  - Masked columns are bit-for-bit untouched.
  - Zero iterations is the identity.
  - Wrapping on both seams on a torus.
- **What he'd see:** press Erode and the slopes soften a step at a time. MP4s of 0, 1, 3 and 10
  units, side by side.

### Slice 4: populate world

- **Packages:** auto Populate (`found_terrain` on the map); hand placement tools on WORLD-EDIT
  (place, remove, move, paint cover); placements kept and re-applied after terrain or water edits;
  the `populated/` cache; New world "start this map now".
- **Risks:** about 40 s per populate at 512² until placement speeds up. Hand placements on faces an
  edit removed.
- **Tests:**
  - Re-applying placements after an edit refuses exactly the ones whose faces went.
  - A stale cache is refused and rebuilt.
  - Founding from a populated map installs without a new founding.

### Later, in order

1. Features (arch, hall, undercut) once terrain-stack merges.
2. Live generator sliders on the 2.5D fields (§6 item 6).
3. Player-facing polish and a map browser.
4. 1024² editing once the speed items land.

## 8. Decisions for Wrysk

Bring these one at a time. Recommendations are mine; he decides.

1. **What a saved map holds.**
   - (a) terrain and intent only, water and life rebuilt on load
   - (b) a full world save at each stage
   - (c) (a) plus an optional populated cache

   **Recommend (c).** Maps then outlive schema bumps, and a finished map still starts at once.
2. **Editing terrain after water is added.**
   - (a) the water goes stale and he re-adds it with a button
   - (b) water is re-added after every edit
   - (c) the water stays live and carries edits, the sim stepping

   **Recommend (a)**, with (c) as a "preview water" toggle.
3. **Size of one erode unit.**
   - (a) 1 iteration
   - (b) 10 iterations
   - (c) a count he sets

   **Recommend (b)**: about 0.3 s at 512², and 10 presses equal one generator run.
4. **Overhangs under erosion.**
   - (a) protect columns with void under their top
   - (b) erode the top surface anyway
   - (c) refuse to erode maps with overhangs

   **Recommend (a).**
5. **Blank options.**
   - (a) flat only
   - (b) flat, bowl and gentle noise
   - (c) also a simple ridge

   **Recommend (b).**
6. **A generated map once edited.**
   - (a) freeze to voxels and keep the seed as a note
   - (b) keep generator settings editable and re-apply hand edits on regenerate
   - (c) ask on first edit

   **Recommend (a).** (b) means a layered non-destructive editor, which belongs with the later
   slider work.
7. **When the terrain changes after populating.**
   - (a) repopulate: auto placements redone, hand ones re-applied
   - (b) keep every survivor whose face still stands
   - (c) refuse terrain edits until he clears the life

   **Recommend (a).**
8. **Where the controls live** (function only; the look is his).
   - (a) stage tabs (Terrain, Water, Life), each with its own tool row
   - (b) a tool rail on one side and a properties panel on the other
   - (c) a bottom bar with the colony brush's ring for picking a tool

   No look recommendation. Functionally, (a) matches his three steps. An HTML mockup of the options
   side by side comes first.
9. **Where maps are kept.**
   - (a) their own list under `user://maps`, shown in the editor and New world
   - (b) mixed into the save slots

   **Recommend (a).**
10. **Dev tool first or player tool first.**
    - (a) built with today's neon components, polished later
    - (b) designed for players from the start

    **Recommend (a).** He said "or give players the option too", so the file format and tools are
    built to last either way.
