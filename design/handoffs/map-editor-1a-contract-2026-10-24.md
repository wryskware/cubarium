---
design_status: exploration
decision_refs: []
---

# Map Editor checkpoint 1a: the contract between core, session and UI

Plan: `design/map-editor-plan-2026-10-24.md` (§0 Wrysk's calls incl. layout D, §2 stage boundaries, §6 map file, §7
session lifecycle, §11 checkpoint 1a). Three packages build against this page at once; a change to it is made here first
and told to the other two.

## Rust core (MAP-CORE, `crates/cubarium-voxel`)

- `World::dry(config) -> Result<World>`: the terrain of `World::new_reporting` with **every water store zero** (free and
  pore water, aquifer, reservoir, atmosphere, clouds), weather/ledger/active sets initialised as a normal world, no
  hydrate, no charge (plan §2; `world.rs:1743-1752`, `:1769-1776`, `:1826-1835`).
- `World::from_terrain(config, materials) -> Result<World>`: a dry world from a material grid in world order.
- Module `cubarium_voxel::map`:
  - `flat_blank(config, ground_m) -> Result<World>`: a dry flat world (rock under soil, one ground level).
  - `MapMeta` (named fields per plan §6: format, required capabilities, dimensions, `voxel_m`, topology, material
    encoding + axis order, provenance {generator, seed, config hash}, revisions/digests; water/population intent fields
    present but empty in 1a).
  - `save_map(dir, &World, &MapMeta, thumb_png: Option<&[u8]>) -> Result<()>`: `map.json` + `terrain.bin`
    (compressed, world order `(y·depth+z)·width+x`) + optional `thumb.png`, staged replace of the whole directory.
  - `load_map(dir) -> Result<(MapMeta, World)>`: validated (format, capabilities by name, bounded decompression,
    known material codes, digest), returns a dry world.
  - `read_info(dir) -> Result<MapInfo>`: reads `map.json` only (name, dims, topology, provenance, format), never terrain.
- CLI: `cubarium-world map new|info` (plan §11).
Exact Rust names may change; MAP-CORE reports the final signatures in its handback and in this page.

## Session and binding (MAP-SESSION, `crates/cubarium-session`, `crates/cubarium-godot`)

`install_editor`: the world installs atomically **paused** (life and water), with **no autosave home**, outlet per the
map's intent (not the forced open of `session.rs:1892`); Continue/Save/gameplay don't treat it as a living world. The free
camera and renderer work on it as on any installed world.

`CubariumSession` methods (GDScript names; same ticket/`take_reply` pattern as `edit_send`):

| Method | Does | Reply |
|---|---|---|
| `map_blank(spec: Dictionary) -> int` | `{size: <catalog id>, kind: "flat", ground_m?: float}`; installs a dry editor world | `{ok, map}` or `{error}` |
| `map_generate(spec: Dictionary) -> int` | `{size: <catalog id>, preset: <terrain preset id>, seed: int}`; terrain only, dry, through the candidate machinery; installs as editor world | `{ok, map}` or `{error}` |
| `map_save(dir: String, name: String, thumb_png: PackedByteArray) -> int` | writes the current editor map to `dir` (absolute) | `{ok, info}` or `{error}` |
| `map_load(dir: String) -> int` | validates and installs as editor world | `{ok, map}` or `{error}` |
| `map_state() -> Dictionary` | never waits | `{state: "none"\|"working"\|"ready"\|"failed", op, progress 0–1, label, error, map, dirty}` |
| `map_info(dir: String) -> Dictionary` | `map.json` only | `{name, width, height, depth, voxel_m, topology, provenance, format}` or `{error}` |
| `map_list(root: String) -> Array` | `map_info` for each subdirectory, reads no terrain | array of info dicts (bad ones carry `error`) |

`map` in replies: `{name, size, width, height, depth, voxel_m, topology, provenance: {generator, seed}}`. Godot passes
absolute directories (`ProjectSettings.globalize_path("user://maps/<name>")`). Errors are refusals by name, never a
crash. Sizes come from the same catalog New World uses (`game/ui/new_world.gd`); the 512² square is catalog `w512`.

## UI (MAP-UI-1, `game/`)

"Map editor" on the title hub (`pause_menu.gd` ITEMS, `main.gd` `_on_menu`). The editor screen in layout **D**
(plan §0, mockup `design/ui/map-editor/option-d.png`): bottom bar with stage, **tool icons in a row** (no
hold-right-click ring), brush size where relevant, and a button at the bar's right that hides/collapses the tabbed panel
(Terrain / Water / Life / Checks / Map) so the whole map shows. 1a fills only what works: Terrain tab with Blank (flat)
and Generate (size, preset, seed); Map tab with name, Save, Load (list from `map_list`), Back to title; other tabs present
and marked "coming". Free camera as on square worlds. Thumbnail: a capture of the view passed to `map_save`.
Until MAP-SESSION lands, the UI tests against a GDScript fake implementing the table above.
