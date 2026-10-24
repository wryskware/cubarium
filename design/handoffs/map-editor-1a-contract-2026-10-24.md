---
design_status: exploration
decision_refs: []
---

# Map Editor checkpoint 1a: the contract between core, session and UI

Plan: `design/map-editor-plan-2026-10-24.md` (§0 Wrysk's calls incl. layout D, §2 stage boundaries, §6 map file, §7
session lifecycle, §11 checkpoint 1a). Three packages build against this page at once; a change to it is made here first
and told to the other two.

## Rust core (MAP-CORE, `crates/cubarium-voxel`)

Implemented core API (all results are `anyhow::Result`; paths accept `impl AsRef<Path>`):

- `World::dry(config: Config) -> Result<World>`: generated terrain, with **every water store zero**
  (free, pore, aquifer, reservoir, atmosphere, clouds). Builds soil, weather, ledger and active sets;
  skips charge and hydrate. Normal `new_reporting` uses the same construction path with charge/hydrate enabled.
- `World::from_terrain(config: Config, materials: Vec<Material>) -> Result<World>`: installs a dry material grid
  in world order, without invoking a generator.
- Public module `cubarium_voxel::map`:
  - `flat_blank(config: Config, ground_m: Option<f64>) -> Result<World>`: bedrock foundation, rock, one soil surface
    row and air above. Surface boundary is floored to voxels; `None` uses the serde/registry field
    `Config::flat_ground_m` (metres). Requires room for foundation, rock, soil and air; retains topology.
  - `MapMeta::new(name: impl Into<String>, world: &World) -> MapMeta`: metadata template, with empty water/population
    intent. Set `meta.provenance.generator`, `seed`, `config_path` and `config_hash` as appropriate.
  - `save_map(dir, world: &World, meta: &MapMeta, thumb_png: Option<&[u8]>) -> Result<()>`: derives current shape,
    resolved inputs, geometry declarations and digests from the world; takes name/provenance/capabilities and empty
    intent from the template. Stages a complete sibling directory, serializes writers with a sibling lock, syncs files,
    replaces the destination and restores the old directory if installation fails. Copies optional thumbnail verbatim.
  - `load_map(dir) -> Result<(MapMeta, World)>`: validates and installs a dry world, retaining the map's outlet state,
    spring, drains and lake datum. The material grid is authoritative; provenance never regenerates it.
  - `read_info(dir) -> Result<MapInfo>`: opens **only** `map.json`. `MapInfo` has public fields `format`, `name`,
    `width`, `height`, `depth`, `voxel_m`, `topology`, `provenance` and `terrain_digest`; also available as `meta.info()`.
- Format 1 is named JSON (`map.json`), one zstd-compressed byte per material in `terrain.bin`, and optional `thumb.png`.
  `material_encoding = "zstd-u8-v1"`, `axis_order = "(y*depth+z)*width+x"`; required capability `"zstd-u8-v1"`.
  JSON carries shape, `resolved_config` (all named world inputs including material properties, climate and raised lakes),
  `declarations` (outlet, outlet state, spring, drains and lake datum), provenance and the revision digests.
  `terrain_bin_digest` is lowercase SHA-256 over exact compressed bytes. `terrain_digest` (T revision) hashes
  `b"cubarium-map-terrain-v1\0"`, little-endian width/height/depth (`u32`), little-endian `voxel_m.to_bits()` (`u64`),
  topology byte (ring 0, torus 1), then exact compressed bytes. This includes shape omitted by `World::terrain_hash`.
- `water_intent` and `population_intent` are null/absent (empty objects also accepted); `water_digest` and
  `population_digest` are null/absent. Nonempty intent/digests are refused in 1a rather than discarded.
- Validation: format/capability/encoding/order by name, finite positive voxel scale, positive bounded dimensions,
  resolved-config shape equality and validation, declaration coordinates, bounded compressed input and decoder window,
  expanded size exactly the cell count, known material codes and both digests. Unknown optional map fields are ignored.
  Reader resource caps: 128 Mi cells, 16 MiB JSON, 128 MiB decoder window. Expansion reads at most cell count + 1 byte.
- Compression reuses the workspace's existing zstd crate and save compression level/checksum; SHA-256 reuses the
  version already used by the GPU crate. The map module adds no unsafe code.
- CLI target remains `cubarium-world map new|info` (plan §11); its binary lives under `crates/cubarium-session`,
  which the MAP-CORE brief forbids editing. Wiring is pending the owner's resolution of that scope conflict.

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
| `map_list(root: String) -> Array` | `map_info` for each subdirectory, reads no terrain | array of info dicts, each with `dir` (its absolute directory; load by `dir`, never by name); bad ones carry `error` |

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
