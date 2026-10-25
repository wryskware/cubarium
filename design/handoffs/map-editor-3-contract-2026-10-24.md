---
design_status: exploration
decision_refs: []
---

# Map Editor checkpoint 3: the contract between brushes, hand founding and UI

Plan: `design/map-editor-plan-2026-10-24.md` (§0 Wrysk's calls and layout D, §2 revisions, §3 live water and its
fallback, §4 population intent, §5 checks, §7 undo, §8 tools, §10 speed, §11 checkpoint 3, §13). The form follows
`design/handoffs/map-editor-2-contract-2026-10-24.md`, and everything that page settled still holds unless this page
says otherwise: the revision counters, the check row schema, `map_state`, `EditorSnapshot`, `install_editor_world`,
the busy rule and the loop's command budget. Base: main e7df4741. Three packages build against this page at once:
**MAP-SCULPT**, **MAP-HAND** and **MAP-UI-3**. A change to the page is made here first and told to the other two.
Merge order: **SCULPT → HAND → UI** (§8).

Conventions carried from checkpoint 2:
- A long verb or a verb that runs on the loop returns a ticket (`int`). Its reply is taken with `take_reply`.
- A reply is `{ok: true, ...}` or `{error: "<code>: words"}`.
- Codes are names, never a crash. The new codes are listed in each package's section.
- `cancel()` cancels a working map operation before its commit, except a chunked undo (§3.5).
- Nothing here picks a look. Every look, icon, wording and placement inside layout D is Wrysk's, and is reported to
  them as pictures.

**Measured costs this page designs around** (`runs/map-water-cost-2026-10-24/run/w512/summary.txt`, 512×128×512,
16 threads, medians):

| What | ms |
|---|---|
| A wet stroke (197 cells) to the first free frame | 103.4 |
| — of it `apply_batch` | 51.1 |
| — of it the feed | 48.3 |
| A quiet water tick | 19.4 (bar 20) |
| One hose send | 10.1 |
| One `EditorSnapshot` clone | 48.5 |

The bar is 50 ms for a wet stroke end to end (plan §13 item 2). WET-STROKE is working on it now. This page specifies
both the live path and the fade fallback, with one switch between them (§2.4).

## 0. Plan claims checked against the code

| Plan claim | Holds? | Evidence | How this contract handles it |
|---|---|---|---|
| The wrap helpers cover negative `z` and the corner | **Holds** in the helpers. `apply_batch` itself does not wrap `z` | `Wrap::z` folds any `i64` on a torus and gives `None` past a ring's wall (`cubarium-rules/src/wrap.rs`, `Wrap::z`). `Wrap::x` folds `x`. `x_span`/`z_span` never lap the axis. `Config::index_at` combines them (`config.rs:676-682`). But `CellEdit.z` is `u32`, and `apply_batch` **skips** `z >= depth` (`world.rs:2311-2313`) | Every brush builds its columns with the helpers, as a set (each column once), before it builds the batch (§1.2). |
| The colony brush model fits terrain sculpting | **Partly** | `colony_brush.gd` collects picks through the stroke and sends **one** frozen `paint` at release (`_commit` `:242`, `payload` `:261-267`), after a `jobs_at` ring at the press (`press` `:101`, `_jobs` `:183`). It has no strength, no rate and no sends while held. Its Rust disc union `colony_brush_columns` (`session.rs:2401-2438`) refuses a sample outside `0..width`/`0..depth` (`:2411-2418`) instead of wrapping it, and has no falloff | Reuse the **shape**: press, sample, release, poll; one send in flight; outcomes taken without waiting. Do not reuse the code. MAP-UI-3 writes `map_brush.gd`, which sends steps while held, paced like the hose (§1.3). MAP-SCULPT writes its own footprint with falloff in `cubarium-voxel` (§2.1). |
| `found_packs` can take a fixed den | **Does not hold** | Its signature has no den (`habitat.rs:2867-2875`). It picks every den itself from prey-component points (`:2944-2992`). It **does** space each new den from every standing pack's den (`:2958-2959`) | A designated den is founded **first**, as a pack, by `found_pack_at` (new, cut from `found_packs`' per-pack body). Then `found_packs` is asked only for the remaining packs, and keeps its spacing from the designated one (§4.1). |
| Each placement try starts from fresh layers (plan §4) | **Holds** | `place_settled` makes fresh layers per try (`found.rs:1042`). `TakenSites` starts empty (`habitat.rs:950`) | Fill-around places the authored entries on each try's fresh layers first. It then seeds with a `Reserved` set: their faces, and their counts subtracted **after** land scaling (§4.1). |
| WORLD-EDIT ops address entities by editor ID | **Does not hold** | `EditCommand` takes runtime IDs (`cubarium-voxel-sim/src/edit.rs:1176-1184`). After Populate, the editor→runtime map is **emptied** (`map_life.rs:634`), because `freeze` returns no runtime IDs (`intent.rs:253`) | `freeze` returns the map (§4.1). Every hand op takes editor IDs and translates them through `EditorLife.ids` (§4.3). |
| A checkpoint 2 map still loads | **Does not hold for a map with water intent after any `Config` field is added** | `W#` hashes the **typed** `resolved_config` (`map.rs:355-364`), and `validate` refuses a mismatch (`map.rs:336-337`). Reading fills the new field's default, so the re-serialised config differs from the one that was hashed. MAP-2-FIX (c0332303) added `map_editor.hose_reach_m` after MAP-WATER (45d3c897). So maps saved with water between the two commits are already refused MAP-COMPAT (a separate fix, landed on main before checkpoint 3's packages merge) verifies `W#` and `P#` so that a newer defaulted field does not refuse the map (§7.3). No package in checkpoint 3 adds a field to `Config`, `Declarations` or `WaterIntent` all the same: the brush and undo settings are session settings (§2.1). |
| Re-apply by itself, "once per terrain revision" | **Harmful once brushes bump `t`** | `life_auto_apply` re-fires whenever `t` moved, the layers are empty and the intent has placeable entries (`map_life.rs:705`, `:714`). Each fire clones a w512 snapshot at the command point (48.5 ms) and pauses the water. A map whose entries are all refused would re-fire on every stroke step | MAP-HAND keys the automatic re-apply on a **layers epoch**, bumped only by a world install (Add water, Rebuild, load), not on `t` (§4.4). |
| Check rows can show lineage names | **Leaks the code identifier** | Row messages are built with `Founder::name()` (`found/checks.rs`, `founding_faces` and `acceptance` rows), and for the pack predator that is its old code name (`cubarium-voxel-fauna/src/manifest.rs:236`) | MAP-HAND adds a display-name helper. Every new message uses it, and checkpoint 2's messages switch to it. Codes stay in `subject.lineage` (§4.5). |
| Top-down view with an elevation heatmap (plan §0) | **Not built in 1a** | Nothing in `game/ui/map_editor.gd`, `crates/cubarium-godot/src/renderer.rs` or the free camera mentions top-down, elevation or heatmap. The free camera's pitch reaches 90° (`render_core/camera.rs:13`), but the torus zoom clamp limits a whole-map view (`free_cam.rs:183-184`) | MAP-SCULPT serves a heightmap (`map_heightmap`). MAP-UI-3 draws a 2D whole-map picture of it with the heatmap toggle (§6). The renderer is not changed. |
| Populate on brushed terrain reads the new ground | **Holds** | `World::water_digest` hashes `terrain_version` (`world.rs:1870`), so after any brush `place_life` reads `PreRoll::from_standing`, not W's stale support sites (`stages.rs`, `place_life_judged`) | Nothing to add. |

## 1. The brush stroke model (shared by SCULPT, HAND's cover brush and UI)

### 1.1 Terms

| Term | Meaning |
|---|---|
| **Stroke** | One press-to-release of a brush tool. The UI numbers it with `stroke: int`, rising per press (today's `map_editor.gd` `stroke` counter). A hose or drain stroke uses the same number. |
| **Step** | One `map_edit` message during a stroke. It carries `samples` (cursor cells since the last step), `radius`, `strength`, and `dt_s` (seconds since the last step was sent). |
| **Footprint** | The union of discs of `radius` columns round each sample's column, wrapped, **each column once**, with a weight `w ∈ (0, 1]` per column: the largest of its falloffs from each sample. |
| **Falloff** | `"smooth"`: `w = (1 − (d/r)²)²` for `d ≤ r`. `"flat"`: `w = 1`. `d` is the wrapped distance in columns (`Wrap::dx`, `Wrap::dz`). A radius of 0 is the sample column only, at `w = 1`. |

### 1.2 One step, in the session

1. **Normalise.** Each sample `[x, y, z]` goes to its column `(Wrap::x(x), Wrap::z(z))`. On a ring, a sample past a
   wall is dropped. A step with no sample left is refused `map_brush: no sample inside the world`.
2. **Footprint.** `sculpt::footprint(wrap, samples, radius, falloff)`, a set built from `x_span`/`z_span`. A step whose
   footprint is larger than `max_columns_per_step` is refused `map_brush_size` with nothing changed.
3. **Heights.** Per column, the change is `w × strength × min(dt_s, max_dt_s)` plus the column's **stroke residual**.
   Its whole part is applied and its fraction is kept for the next step of the same stroke, so a slow loop makes
   bigger steps at the same rate. Each kind's rule is in §2.2.
4. **Batch.** The `CellEdit`s go through one `World::apply_batch_logged` (§2.1). That is `apply_batch` returning the
   per-cell `was`/`now` it committed, with live water carried by `set_material` as today.
5. **Life.** See §2.3: which life the changed cells touch, then carry (if on) or removal.
6. **Books and rows.** The step's `LastAction` closure, any `displaced_out` delta, faded water, and the
   removed-by-edits row (§5).
7. **Revisions.** `t += 1` if any cell changed. `water += 1` if any changed cell was wet, or water was faded. `p += 1`
   if life was removed or carried. `w` does not move: brushes are not water intent.

### 1.3 Pacing a held stroke against the loop

- The loop's command point drains messages for at most `COMMAND_BUDGET` = one 50 ms period (`session.rs:1518-1521`),
  checked **between** messages (`:1686`). One step is one message and is never split.
- **One step in flight** (the hose's rule, `map_editor.gd` `pour`). While a step waits for its reply, the UI keeps
  sampling the cursor, de-duplicates columns, and keeps the latest `max_samples_per_step` samples. It sends them all
  as the next step once the reply is taken, with `dt_s` measured since the last send.
- So at most one step runs per loop pass. The water's period (tick and feed) still runs between steps. At w512 wet
  that is about 8 steps a second today (51 + 48 + 19 ms), and the brush's rate is kept by `dt_s`.
- `dt_s` is capped at `max_dt_s`, so a stall never lands as a cliff.

### 1.4 A stroke becomes one undo transaction

- The first step with a new `stroke` opens a transaction (§3). Later steps with the same `stroke` add to it.
- The transaction closes on any of these:
  - `{op: "stroke_end", stroke}`, or `end: true` on a step;
  - a step with a different `stroke`;
  - any other op that records a transaction, or undo or redo;
  - `stroke_idle_ms` with no step (checked at the loop's command point).
- A closed transaction that nets to no change (every cell's first `was` equals its last `now`, and nothing else) is
  dropped.
- Hose and drain sends with the same `stroke` group the same way, which puts checkpoint 2's reserved `stroke` field
  to use.

## 2. MAP-SCULPT (sim + session, opus-high)

### 2.1 Core (`crates/cubarium-voxel`, new `src/sculpt.rs`; `world.rs` and `editor_water.rs` additions)

```rust
pub enum Falloff { Smooth, Flat }
pub struct Footprint { pub columns: Vec<(u32, u32, f32)> }   // (x, z, w), each column once, sorted
pub fn footprint(wrap: Wrap, samples: &[(u32, u32)], radius: u32, falloff: Falloff) -> Footprint;

pub enum SculptKind { Raise, Lower, Flatten { target_y: u32 }, Smooth }
pub struct ColumnShift { pub x: u32, pub z: u32, pub old_top: Option<u32>, pub new_top: Option<u32> }
/// Edits for one step, read-only on `world`. Returns the edits, each column's shift, the columns skipped and why.
pub fn sculpt_edits(world: &World, fp: &Footprint, kind: SculptKind, amount: &mut FxHashMap<(u32, u32), f32>,
                    cfg: &SculptConfig) -> SculptPlan { edits: Vec<CellEdit>, shifts: Vec<ColumnShift>, skipped: Skipped };
pub fn paint_edits(world: &World, fp: &Footprint, material: Material /* Soil | Rock */, depth: u32,
                   painted: &mut FxHashSet<(u32, u32)>) -> SculptPlan;
pub struct Skipped { pub built: usize, pub bedrock: usize, pub ceiling: usize, pub floor: usize }

impl World {
    pub fn apply_batch_logged(&mut self, edits: &[CellEdit]) -> (Committed, Vec<CellChange>);
    /// The free water in these columns, removed and booked as a withdrawal (`user_in −=`), like RemoveWater.
    pub fn fade_water(&mut self, columns: &[(u32, u32)]) -> f64;
}
pub struct CellChange { pub cell: u32, pub was: Material, pub now: Material }   // 8 bytes
```

- **Column rules.** The column's *top* is `surface_y(x, z)`.
  - Raise adds cells above the top. A new cell copies the top's material when it is Soil or Rock, and is Soil
    otherwise. Raise stops `top_margin_cells` below the world's top.
  - Lower removes cells from the top while they are Soil or Rock. It never removes Bedrock (counted `floor`), and never
    touches a built material (StoneWall, Door, TimberWall, EarthWall and the rest: counted `built`).
  - Flatten moves each top toward `target_y`, by at most that column's amount.
  - Smooth moves each top toward the mean top of its wrapped `smooth_radius_cells` neighbourhood, read before the step
    writes anything.
  - Paint sets the top `depth` cells of the top solid run, Soil or Rock only, once per column per stroke. Bedrock and
    built cells are left as they are.
  - A column with a built top is skipped whole by every kind.
- **Settings are session settings, not map content.** `pub struct SculptConfig` with its own `registry()` (`map_sculpt.*`
  rows), held in the session's `Editor`, the way checkpoint 2 holds `EditorLifeConfig`.
  - **Never a field of `Config`**: that would change `W#` for every saved map (§0).
  - Rows: `radius_max` (16), `strength_cells_s` (4.0, the UI offers multiples), `max_dt_s` (0.25),
    `max_columns_per_step` (4096), `max_samples_per_step` (64), `paint_depth_max` (8), `top_margin_cells` (2),
    `smooth_radius_cells` (1), `stroke_idle_ms` (2000), `brush_water_live` (true; §2.4), `fade_margin_cells` (1),
    `carry_life` (false; §2.3), `undo_budget_mb` (256), `undo_snapshot_cells` (1 000 000), `undo_chunk_cells` (2048).
  - The values in parentheses are starting values, not decided numbers. Tests never pin them.
  - Regenerate `design/parameters.md` with the new rows.

### 2.2 Session (`crates/cubarium-session`, new `src/map_sculpt.rs` and `src/map_undo.rs`)

`map_edit` ops (at a loop command point, through checkpoint 2's dispatcher):

| Op | Spec in | Reply |
|---|---|---|
| `sculpt` | `{kind: "raise"\|"lower"\|"flatten"\|"smooth", stroke: int, samples: [[x,y,z]…], radius: int, strength?: float (cells/s; default the row), falloff?: "smooth"\|"flat", dt_s: float, target_y?: int (flatten; default the first sample's top at the stroke's first step), end?: bool}` | `{ok, stroke, step, txn, changed: {cells, columns}, skipped: {built, bedrock, ceiling, floor}, removed: [Removed], carried: [Carried], water: {mode: "live"\|"fade", wet_cells, faded_m3, displaced_m3, last: {action, before_m3, authored_m3, after_m3, closed}}, rows: [Row]}` |
| `paint` | `{material: "soil"\|"rock", depth: int, stroke, samples, radius, end?}` | as `sculpt`, with no `carried` |
| `stroke_end` | `{stroke}` | `{ok, txn: int \| null}` (null: nothing to keep) |
| `undo` / `redo` | `{}` | §3.4 |
| `brush_water` | `{mode: "live"\|"fade"}` | `{ok, mode}` (the dev switch; the default is the row) |

- `Removed` is `{id (editor), kind, code, display, at: [x,y,z]}`.
- `Carried` is `{id, kind, from: [x,y,z], to: [x,y,z]}`.
- Refusals: `map_brush` (a malformed spec, an unknown kind or material, `depth` above the row), `map_brush_size`,
  `map_none`, and `map_busy`.
- The busy rule widens. `sculpt`, `paint`, the `life_*` ops (§4.3), `undo` and `redo` reply `map_busy` whenever
  checkpoint 2's water edits do: `water.busy` is set, or a map operation other than a save is working. They also reply
  `map_busy` while a chunked undo works.
- Brushes work at every water stage except `preparing`. On a dry map (`dry`), sculpting is the main case: no water is
  involved and no life exists.
- **Blank, Generate and Load clear the undo and redo stacks**, and so does **Populate** (§3.3).

`map_state()` adds:

```
sculpt: {brush_water: "live" | "fade", carry_life: bool,
         stroke: null | {id, kind, steps, cells_changed},
         faded_m3,                                   # since the last Rebuild or Add water
         limits: {radius_max, strength_cells_s, paint_depth_max, max_columns_per_step}},
undo:   {can_undo, can_redo, undo_label, redo_label, depth, redo_depth, bytes, budget_bytes, trimmed, working: bool},
heights_t,                                           # the t the heightmap was last refreshed at
water.stale_why: ["inputs" | "faded", …]             # beside checkpoint 2's stage; empty unless stale
```

- **Binding (GDScript).** Add a block after checkpoint 2's life block, `// --- Map sculpt and undo`, with one method:
  `map_heightmap() -> VarDictionary`.
  - It never waits. It returns `{t, width, depth, height, top: PackedByteArray}`, where `top` is the top solid row
    per column as a little-endian `u16` in column order `z·width + x`, with `0xFFFF` for a column with no solid.
  - The session keeps the heightmap in `Editor.heights`. It is rebuilt whole on an install and patched for the
    changed columns on each step.
  - Everything else travels through `map_edit`.
- **Notices.** `map_undo` with `"trimmed: N oldest edits dropped to stay under the undo budget"` whenever eviction
  happens (§3.2).

### 2.3 Life on changed cells (SCULPT finds it, HAND's seam removes or carries it)

- `cubarium-voxel-sim/src/found/terrain_life.rs` (new, SCULPT):
  `pub fn life_on_cells(world: &World, flora: &Flora, fauna: &Fauna, changed: &[CellChange]) -> Vec<RuntimeRef>`,
  where `RuntimeRef` is `Stand(u64) | Animal(u64) | Clutch(Site) | Cover(Site) | Den(u64 pack)`.
  - A thing standing on support `Site s` is hit when any changed cell in its column lies in `s.y ..= s.y + h`. `h` is 1
    for plants, cover and eggs, and the body's headroom in voxels for a body. A flyer aloft is hit only when its cell
    is now solid.
  - A cave's life under the changed cells is not hit, because its cells did not change.
- **A den is never removed by a brush.** A hit den becomes an error row, `den_ground` ("the brush changed the ground
  under the Veilhound den; designate it again"). Its pack and entry stay, and re-apply then judges the den by its
  placement check.
- **Order within a step.** First `apply_batch_logged`, then `life_on_cells`. Then, only if `carry_life` is on and the
  kind is a column shift (raise, lower, flatten, smooth), `map_hand::carry_on_shift(e, sim, &shifts, &hits)` (HAND)
  moves what it can. Every hit left goes through `map_hand::remove_entries(e, sim, &ids, Cause::Edit)` (HAND), and
  its entries are recorded in the transaction.
- Wrysk's call 4: "just delete plants or animals on terrain that moves. unless its easy to move them with the terrain".
  Carry stays off until HAND shows it clean, and its default is Wrysk's (§10).

### 2.4 Live water and the fade fallback: one switch

`SculptConfig.brush_water_live` (the row) chooses the path. `map_edit({op: "brush_water"})` sets it for the session,
so the two can be compared side by side. The parent sets the row's default once WET-STROKE reports: live if a wet
stroke is ≤ 50 ms end to end, fade if not.

| | **Live** (`brush_water_live = true`) | **Fade** (`false`) |
|---|---|---|
| A step on wet cells | `apply_batch` carries the water (`set_material` keeps what fits and moves the rest to the nearest void). The next ticks let it flow | `fade_water` first takes the free water out of the footprint's columns and a `fade_margin_cells` ring round them. It is booked as a withdrawal, and the water intent is **not** changed. Then `apply_batch` runs on dry cells |
| Water stage | unchanged (`live` stays `live`) | `stale`, with `stale_why` holding `"faded"`. The rest of the map's water still runs, and the hose and drain still work |
| Books | `last = {action: "sculpt", authored_m3: 0}`, closed. Any `displaced_out` delta becomes an error row | `last = {action: "fade", authored_m3: −faded}`, closed. `sculpt.faded_m3` grows |
| What the UI shows | Nothing new: the water moves | Rebuild offered, as for checkpoint 2's `stale`. An expectations row, `water_faded`: "brushes faded 12.3 m³ of water; Rebuild water to restore it" |
| Rebuild | as checkpoint 2 | as checkpoint 2. The total comes back as the initial inventory plus the authored net, so the faded water returns, though not where it was. `faded_m3` resets to 0, `stale_why` clears, and the stage becomes `live` |

- **Risk.** Removed water may pop in the picture: the plan's "faded, shown" has no renderer fade behind it today.
  MAP-UI-3 records an MP4 of a faded stroke for Wrysk. If it pops, an eased water fade is renderer-lane work (§10).
- **The fade must be measured to be worth having.** MAP-SCULPT adds a headless example,
  `crates/cubarium/examples/map_sculpt_cost.rs`. It is a new file, so it stays clear of WET-STROKE's work on
  `map_water_cost.rs`. At w512 it measures:
  - a radius-8 step on dry ground, on wet ground live, and on wet ground faded, each end to end to the first free
    frame, split into the edit and the feed;
  - one undo of a 2 048-cell stroke.

  It runs as **one labd job** that SCULPT submits and does not wait on, handing back the job id. Output goes to
  `runs/map-sculpt-cost-2026-10-24/`.

## 3. Undo transactions (SCULPT owns the engine; HAND records into it)

### 3.1 The type

```rust
pub(crate) struct Txn {
    pub id: u64,                          // session-monotonic; replies name it as `txn`
    pub label: String,                    // "raise", "paint rock", "place frondgrazer", "hose", …
    pub stroke: Option<i64>,
    pub terrain: Option<TerrainChange>,
    pub life: Option<LifeChange>,
    pub water: Option<WaterChange>,
    pub faded_m3: f64,                    // informational: fade is not undone
    pub bytes: usize,                     // its share of the budget
}
pub(crate) enum TerrainChange {
    Cells(FxHashMap<u32, (Material, Material)>),             // cell → (first was, last now)
    Snapshot { before: Arc<[u8]>, after: Arc<[u8]>, cells: usize },   // zstd of the whole material grid
}
pub(crate) struct LifeChange {                          // HAND's `Entry` (§4.1)
    pub removed: Vec<Entry>, pub added: Vec<Entry>, pub moved: Vec<(Entry, Entry)>,  // (before, after)
    pub mode_before: Option<Mode>,                      // set when the op changed the mode
}
pub(crate) enum WaterChange {
    Pours(Vec<([u32; 3], f64)>),                        // hose/drain stroke: net m³ per cell, signed
    Input { op: String, before: Value, after: Value },  // spring, outlet, water_table, lake_level, raised_lake
}
pub(crate) struct UndoStack { /* undo: VecDeque<Txn>, redo: Vec<Txn>, open: Option<Txn>, bytes, trimmed */ }
impl UndoStack {
    pub(crate) fn open_or_extend(&mut self, stroke: Option<i64>, label: &str) -> &mut Txn;
    pub(crate) fn record(&mut self, txn: Txn) -> u64;   // a one-shot op (HAND's place/remove/move/den)
    pub(crate) fn close(&mut self, budget: &SculptConfig) -> Option<u64>;
    pub(crate) fn clear(&mut self, why: &'static str);
}
```

- It lives in `Editor.undo: UndoStack` (SCULPT's field).
- HAND records its ops with `record`, and gets life back on undo through its own seam functions (§4.3).
- Erosion's carried residual (plan §7) joins this type in checkpoint 4.

### 3.2 The memory bound and what happens past it

- `bytes` counts: cells at 8 bytes each, snapshots at their compressed size, entries at their JSON length, and pours
  at 20 bytes each.
- **Snapshots.** When an open transaction's cell map passes `undo_snapshot_cells`, it turns into a `Snapshot`.
  1. `before` is rebuilt as the current material with every `was` laid back on a copy, then compressed.
  2. `after` is the current material, compressed.
  3. The cell map is dropped.

  Checkpoint 3's strokes rarely get there. The path exists for large operations and for erosion, and SCULPT's own
  test exercises it with a low threshold.
- **Eviction.** After each close, the oldest transactions are evicted while `bytes > undo_budget_mb` and more than one
  is kept. Each one evicted adds to `undo.trimmed` and raises a `map_undo` notice. Undo then stops at the oldest one
  kept.
- **A transaction larger than the budget by itself** is kept as the only one. Losing the edit just made would be worse
  than holding the memory.
- History is never saved. A loaded map starts with an empty history.

### 3.3 What clears the history

Blank, Generate, Load and a Populate commit clear both stacks. `undo_label` then says why ("history cleared by
Populate"). Each of them replaces the world or the whole population, and undoing an older edit across one would act
on things that no longer exist.

Add water, Rebuild and a re-apply do **not** clear the history:
- terrain undo still works on the new water through `apply_batch`;
- life undo goes by editor ID, and a re-apply keeps `EditorLife.ids` current.

### 3.4 `undo` and `redo`

- Each closes any open transaction first.
- An empty stack replies `map_nothing_to_undo` or `map_nothing_to_redo`.

Undo applies a transaction backwards; redo applies it forwards:

1. **Terrain.** `apply_batch_logged` with each cell's `was` (redo: `now`). So **water is carried, not reset** (plan
   §7). A snapshot is decompressed, compared with the current grid, and only the cells that differ go in the batch.
2. **Life.** `added` → `remove_entries`, `removed` → `restore_entries` (through the real placement checks; a refused
   one stays in the intent and is listed), `moved` → `move_entry` back. Redo reverses each.
   - The life a terrain undo now touches is handled as in §2.3 and listed as removed by the undo.
3. **Water.**
   - `Pours`: each positive net is taken back out of its cell with `RemoveWater`, up to what is there, and the rest is
     withdrawn from the aquifer (`ChargeAquifer`, as `map::apply_authored` does). Each negative net is poured back
     with checkpoint 2's `pour`. The authored pours in the intent are adjusted by the same amounts. A withdrawal the
     aquifer cannot cover is `short_m3`, an error row as in checkpoint 2.
   - `Input`: replayed through checkpoint 2's `water_edit` with the `before` value, so the same validation and the
     same staleness apply.
4. **Rows.** Any undo that touched terrain on a map with water adds an expectations row, `undo_water`: "water may
   differ from before the undone edit" (plan §7). Faded water is not restored by undo, and the row says so when
   `faded_m3 > 0`.

Reply: `{ok, txn, label, removed: [Removed], restored: [id], refused: [{id, kind, reason}], water: {authored_m3,
short_m3}, rows: [Row], undo: <map_state().undo>}`.

### 3.5 Long undos are chunked

- Undo or redo of more than `undo_chunk_cells` cells becomes a map operation: `state: "working"`, `op: "undo"` or
  `"redo"`, with progress.
- The loop applies one chunk per pass, from `Loop::map_sculpt_poll` (called beside `map_life_poll` in
  `Loop::advance`), so the water's period runs between chunks.
- `committing` is set from the start. `cancel()` is therefore a no-op: a half-undone stroke would be neither state.
- The ticket's reply arrives when the last chunk lands.
- At a w512 wet cost of about 0.26 ms a cell, a 10 000-cell stroke undone in one message would hold the loop for
  about 2.6 s. Chunking avoids that.

### 3.6 Undo and the revisions

- The counters only go up (checkpoint 2: they never reset). An undo bumps `t` if it touched terrain, `p` if it touched
  life, and `w` and `water` if it touched water, exactly as the forward edit did.
- The **digests** are content digests, computed at save (`T#`, `W#`, `P#`). Undoing back to identical content gives
  the identical digests, so a `water.bin` keyed by them matches again.
- Check rows tagged with the counters from before stay out of date and rerun, as for any edit.

## 4. MAP-HAND (sim + session, opus-high)

### 4.1 Sim (`crates/cubarium-voxel-sim`)

`found/intent.rs`:

```rust
pub enum Entry { Plant(PlantEntry), Animal(AnimalEntry), Den(DenEntry), Cover(CoverEntry), Extra(Extra) }
impl Entry { pub fn id(&self) -> u64; pub fn kind(&self) -> &'static str; pub fn code(&self) -> &str;
             pub fn face(&self) -> Option<[u32; 3]>; }
impl PopulationIntent {
    pub fn get(&self, id: u64) -> Option<Entry>;
    pub fn take(&mut self, id: u64) -> Option<Entry>;     // removes it; a den takes no member with it
    pub fn put(&mut self, e: Entry);                      // replaces by id, or adds (id < next_id)
    pub fn issue(&mut self) -> u64;                       // the next editor ID
}
pub struct Frozen { pub intent: PopulationIntent, pub ids: BTreeMap<u64, RuntimeId> }
pub fn freeze(world: &World, flora: &Flora, fauna: &Fauna, next_id: &mut u64) -> Frozen;          // signature change
pub fn freeze_around(world: &World, flora: &Flora, fauna: &Fauna, fixed: &PopulationIntent,
                     fixed_ids: &BTreeMap<u64, RuntimeId>, next_id: &mut u64) -> Frozen;
pub struct Placed { pub ids: BTreeMap<u64, RuntimeId>, pub refused: Vec<Refusal>, pub approximate: usize }
/// `apply`'s loop, reusable on a live Edit: plants and cover, dens, bodies, eggs, riders, in that order.
pub fn place_entries(e: &mut Edit<'_>, entries: &[Entry], packs: &mut BTreeMap<u64, u64>) -> Placed;
```

- `freeze_around` keeps every entry of `fixed` that `fixed_ids` names, with its editor ID and its fields, and freezes
  everything else with new IDs. **A refused entry of `fixed` (no runtime ID) is kept too, unchanged and still refused**
  (plan §4: refusals are "kept, never dropped"); Fill around never loses an authored entry. (Amended after MAP-3-INDEP.)
- `apply` becomes `place_entries` on fresh layers. Its contract from checkpoint 2 is unchanged.

`found/stages.rs`: `Population::Around(Box<PopulationIntent>)`, the authored entries fixed plus the automatic fill.
- Its branch in `place_life_judged` runs each try on a clone with fresh layers:
  1. `place_entries` of the authored entries;
  2. `habitat::seed_pre_rolled_reserved` (below).

  The verdict judges the whole result.
- `of_map`: mode `automatic` **with entries** gives `Around`. Mode `automatic` with none gives `Automatic`, as before.

`habitat.rs`:

```rust
pub struct Reserved { pub faces: FxHashSet<Site>, pub bodies: [usize; Founder::COUNT],
                      pub packs: [usize; Founder::COUNT], pub stands: [usize; Species::COUNT] }
pub(crate) fn seed_pre_rolled_reserved(world, flora, fauna, pre, counts, reserved: &Reserved, watcher) -> Seeded;
pub fn found_pack_at(world: &World, flora: &Flora, fauna: &mut Fauna, founder: Founder, den: Site,
                     stores: StartingStores, size: Option<usize>) -> Result<u64, String>;
```

- `seed_pre_rolled_reserved` is `seed_pre_rolled_watched` with `TakenSites` seeded from `reserved.faces`. It
  subtracts the reserved counts **after** `scaled_founder_counts` and the species caps are scaled, saturating at
  zero. A pack lineage's `found_packs` is asked for `want − reserved.packs`, and keeps its den spacing from the
  designated ones (`:2958-2959`).
- `found_pack_at` is `found_packs`' per-pack body for a given den:
  - the den's dry footprint and headroom;
  - `FoundPack` with the founding's arrival stores;
  - `set_den` with the den's own `den_quality` choice.

  It skips the founding-component and prey-component reads (route graphs, 0.3–2.7 s a lineage). Those come from the
  route cache as expectations (§5).
- `seed_pre_rolled_watched` keeps its behaviour. HAND checks that bodies already respect occupied faces and notes it
  in the handback.

`found/checks.rs`:
- The background tier gains a `dens` check. For each den entry, it asks whether the den is on its lineage's founding
  faces, whether its walking component holds prey, and what its `DenChoice` is (open ground is an expectation).
- `founding_faces` runs for every lineage with an entry or a wanted count, not only `Founding::Bodies` ones.
- `background` hands its route data to the session as a `RouteCache` (§5).
- Add `pub fn display(f: Founder) -> &'static str` (the pack predator is "Veilhound"), and use it in every row
  message.

`cubarium-voxel/src/map.rs` (HAND):
- the capability `population-around-v1`.
- The load-time digest fix is MAP-COMPAT's (§7.3); HAND builds on whatever it landed.

### 4.2 Population modes, settled

| Mode | Entries | New world founds (`of_map`) | Editor Populate |
|---|---|---|---|
| `none` | none | nothing | — |
| `none` | some | nothing. The first hand placement switches the mode to `authored` and says so in its reply | — |
| `authored` | some | exactly the entries | `fill` or `replace` (below) |
| `automatic` | none | the table | — |
| `automatic` | some | **`Around`**: the entries fixed, the table filled round them | `fill` or `replace` |

`map_populate(spec)` gains `fill?: bool` beside checkpoint 2's `replace?`:
- With entries present and neither flag set, the reply stays `map_populated`, and its words now name both choices.
- `fill: true` runs `Around` on the snapshot, then `freeze_around`. The authored IDs are kept, and the new life gets
  new IDs.
- `replace: true` runs as in checkpoint 2.
- Both commit mode `authored` and fill `EditorLife.ids` from `Frozen.ids`.
- A Populate commit clears the undo history (§3.3).

### 4.3 Session (new `src/map_hand.rs`; `map_life.rs` and `map_checks.rs` stay HAND's)

`map_edit` ops. Each needs water stage `live` or `stale` (`map_dry` otherwise), runs at a command point, records one
transaction, and bumps `p`:

| Op | Spec in | Reply |
|---|---|---|
| `life_place` | `{kind: "animal"\|"plant", code: <lineage or species code>, at: {face: [x,y,z]} \| {aloft: [x_m,y_m,z_m]}, stage?: …, heading_rad?, fullness?, pack?: <den editor id>}` | `{ok, id, entry, txn, mode, rows: [Row]}`. Refusal: `map_place_refused: <the edit check's reason>`, nothing added, and a `place` error row with the subject |
| `life_remove` | `{id}` | `{ok, removed: [Removed], txn}`. A den takes its pack's members with it, and all are listed. Removing a pack's last adult takes its den too. An egg entry takes its whole clutch at that site. Refusal: `map_life_id` |
| `life_move` | `{id, at}` | `{ok, id, from, to, txn, rows}`. On a refused entry (no runtime), this is a repair: it tries the new spot, and a success places it live. Refusal: `map_place_refused`, `map_life_id` |
| `life_den` | `{code, face}` designates a **new** den: `found_pack_at` founds a full pack there, and the den and its members become entries. `{pack: <den id>, face}` **moves** a den: `set_den`, with the members kept | `{ok, den: {id, face, choice}, members: [id], txn, rows}`. Refusals: `map_den` (with the check's reason), `map_life_id` |
| `life_cover` | `{stroke, samples, radius, code, amount, clear?: bool, end?}`, on §1's stroke model (footprint from `sculpt::footprint`, the surface site per column) | `{ok, txn, painted, cleared, refused: n}`. One `CoverEntry` per stroke. `clear` removes faces from existing cover entries and drops any left empty |

Seam functions, for SCULPT's life removal and its undo engine. They live in `map_hand.rs`, and HAND's **first
commit** holds them as stubs:

```rust
pub(crate) enum Cause { Edit, Undo, Hand }
pub(crate) fn remove_entries(e: &mut Editor, sim: &mut Sim, ids: &[u64], cause: Cause) -> Vec<Entry>;
pub(crate) fn restore_entries(e: &mut Editor, sim: &mut Sim, entries: &[Entry]) -> Placed;
pub(crate) fn move_entry(e: &mut Editor, sim: &mut Sim, before: &Entry, after: &Entry) -> Result<(), String>;
pub(crate) fn carry_on_shift(e: &mut Editor, sim: &mut Sim, shifts: &[ColumnShift], hits: &[RuntimeRef])
    -> (Vec<Carried>, Vec<RuntimeRef> /* left to remove */);
impl EditorLife { pub(crate) fn editor_id(&self, r: &RuntimeRef) -> Option<u64>; }
```

- `carry_on_shift`: a thing on a shifted column's old top moves by `new_top − old_top` through `move_plant` or
  `move_animal`. A move the checks refuse falls back to removal. The stub returns every hit as left to remove.

Bindings, in the block after SCULPT's, `// --- Map hand life`. All three never wait (they read `Editor` under its
lock):
- `map_life_catalog() -> VarDictionary` is `{lineages: [{code, display, stages, pack: bool, flyer: bool}], species:
  [{code, display, stages}]}`.
- `map_life_entries(filter: VarDictionary) -> VarDictionary` takes `{kind?, offset?, limit?}`. It returns `{total,
  entries: [{id, kind, code, display, face, stage, pack, placed: bool, refused: null | reason}]}`, paged, because a
  Populate gives thousands.
- `map_life_pick(pick: VarDictionary) -> VarDictionary` takes `free_pick()` as is. It goes `animal`/`stand` runtime
  ID → editor ID, else the entries on the picked support face (eggs, cover, refused entries). It returns `{id, kind,
  code, display, face}` or `{}`.

`map_state().life` adds:
- `dens: [{id, code, display, face, members, placed}]`;
- `fill_ready: bool` (the water steps and the intent has entries);
- `route_cache: {state: "none" | "current" | "out_of_date", as_of_tick}`.

### 4.4 Fixes to checkpoint 2's life code (HAND)

- **Life commit.** `life_commit` takes `Frozen.ids` instead of clearing `EditorLife.ids` (`map_life.rs:634`).
- **Automatic re-apply.** It is keyed on `EditorLife.layers_epoch`, which `install_editor_world` and an editor
  install bump. It no longer keys on `t` (`map_life.rs:705`, `:714`).
- **Removed rows.** `removed_by_edit` rows accumulate, one per transaction (`id` `removed_by_edit:txn<N>`), in a list
  bounded by `removed_rows_max` (a `map_life.*` row). They are posted with `set_op_rows`, and undoing a transaction
  drops its row.
  - Checkpoint 2's `set_op_rows` replaces **all** rows of a check. That is why the rows are kept as a list.

## 5. Quick checks: what runs per placement and per stroke step, and their budget

**Neither path takes an `EditorSnapshot`**, which costs 48.5 ms at w512 on the loop. Both run inline in the op at the
command point, on the live world, and return their rows in the reply as well as posting them as op rows tagged with
the new revisions. The debounced quick tier (250 ms after the last revision change, on a snapshot) and the background
tier (1 500 ms) still follow, as in checkpoint 2.

| When | Check (row `check`) | Group | Source | Target budget at w512 |
|---|---|---|---|---|
| Each placement | the edit API's own check: body fit, stance, headroom, egg site, rider host, plant site (`place`) | errors (refused) | `fauna/src/edit.rs:385-440`, `flora/src/edit.rs:137` | ≤ 5 ms for all placement rows together |
| Each placement | is the body on its lineage's founding faces (`place`)? | expectations | `RouteCache` lookup | (in the 5 ms) |
| Each den | dry footprint and headroom (`den`) | errors | `found_pack_at` | (in the 5 ms) |
| Each den | on the founding faces? does its walking component hold prey? open ground? (`den`) | expectations | `RouteCache` and `den_quality` | (in the 5 ms) |
| Any of the above with no current cache | `route_pending`: "route checks run when editing pauses" | expectations | — | — |
| Each stroke step | life removed (`removed_by_edit`) and, if on, carried | removed | §2.3 | ≤ 2 ms beyond the edit itself |
| Each stroke step | `displaced_out` grew (`displaced_out`) | errors | the step's ledger delta | (in the 2 ms) |
| Each stroke step | the books' closure (`books`) | errors (when open) | `LastAction` | (in the 2 ms) |
| Each stroke step | water faded (`water_faded`), den ground changed (`den_ground`) | expectations, errors | §2.3, §2.4 | (in the 2 ms) |

- **`RouteCache`**: `{t, water, tick, faces: [Option<Arc<FxHashSet<Site>>>; Founder::COUNT], components:
  [Option<Arc<FxHashMap<Site, usize>>>; …], prey: [Option<Arc<FxHashSet<usize>>>; …]}`, kept in `EditorChecks`.
  - It is built by the background tier's `founding_faces` and `dens` steps.
  - It is current while `t` and `water` are the ones it was built at. Like checkpoint 2's rows, ticks do not age it,
    and it reports `as_of_tick`.
  - Placements change only `p`, so the cache stays current while you place, and the den and body expectations appear
    as you go (Wrysk's call 1).
- The budgets are targets. Each package measures its own and reports the numbers in its handback. Tests do not
  assert them.
- Declarations broken by a stroke (an outlet or raised lake under the brush) appear from the debounced quick tier
  (`declaration`), a quarter-second after the stroke stops. They are not checked inline per step.

## 6. MAP-UI-3 (Godot, opus-high)

Built from today's neon components, in layout D. Icons, wording, grouping and placement are reported to Wrysk as
labelled PNG sheets, never decided.

- **Terrain tools** in the bottom bar's tool row (`TOOLS["Terrain"]`): raise, lower, flatten, smooth and paint. How
  they are grouped (raise and lower as one chip or two, for instance) is Wrysk's; all five functions must be reachable.
  They join `LIVE_TOOLS` once the binding has the ops.
- **Brush size and strength.**
  - Enable today's disabled "Brush size" dot slider, in cells, for the brush tools and cover. (The hose keeps its own
    reach row; a size for it is Wrysk's call.)
  - Add a strength control offering multiples of `sculpt.limits.strength_cells_s`, as the hose offers multiples of
    `hose_m3_s`.
  - Paint adds a material choice (soil or rock) and a depth.
- **`map_brush.gd`** (new, modelled on `colony_brush.gd`'s press, sample, release and poll):
  - one step in flight;
  - samples accrue and are de-duplicated while waiting;
  - `dt_s` is measured since the last send;
  - `stroke` rises per press;
  - `end: true` goes on the release's last step, or `stroke_end` when the release has no new samples.
  - The pointer uses the existing `free_set_pointer`. A footprint outline drawn on the terrain would be renderer work
    (§10).
- **Undo and redo.** Buttons, enabled from `map_state().undo`, plus Ctrl+Z and Ctrl+Shift+Z (default keys, vetoable).
  - Show `undo_label`, and the history-cleared or trimmed text.
  - While `undo.working`, show progress, and do not show Cancel.
- **Life tab.**
  - A species picker from `map_life_catalog()`, showing `display` names only. The pack predator shows as Veilhound,
    and its code identifier never reaches the screen.
  - Place on a pick.
  - Move and remove by `map_life_pick(view.free_pick())`.
  - Designate a den, and move a den.
  - Cover paint and clear with the brush.
  - A paged entry list from `map_life_entries` that shows refused entries with their reason and fly-to.
  - Populate offers **Fill around** and **Replace** when entries exist (the wording is Wrysk's).
- **Checks tab.** New check names render through checkpoint 2's row code: `place`, `den`, `route_pending`,
  `removed_by_edit`, `water_faded`, `den_ground`, `undo_water` and `population_mode_read`. Rows from placements
  appear as they land.
- **Water tab.**
  - When `water.stale_why` holds `"faded"`, Rebuild is prominent with the faded volume.
  - `sculpt.brush_water` is shown as plain dev text, so the two modes are told apart in pictures.
- **Top-down view (plan §0).**
  - A whole-map 2D picture drawn from `map_heightmap()`. It is fetched only when `revisions.t` moved, and at most a few
    times a second.
  - It has a plain relief and the heatmap toggle on the standard heatmap gradient. The gradient's exact stops, the
    view's placement and how it opens are Wrysk's.
  - Optionally, a "look straight down" control on the free camera (`free_orbit` to a 90° pitch), which the torus zoom
    clamp limits.
- Add the new methods to `METHODS` in `map_editor.gd`, so the real binding is used only once all of them exist.
- **Pictures for Wrysk.**
  - Headless shots as labelled PNG sheets: the Terrain tools, the Life tab with placements and rows, the Checks tab,
    the heatmap view.
  - After the merge, on the real session: an MP4 of a live stroke and a faded stroke (x264 yuv444p crf 12, side by
    side). The parent schedules it as a labd job.

**Fake session** (`game/tests/map_session_fake.gd`), the behaviour the UI's tests drive:

- **`sculpt` and `paint`.**
  - The reply stays `pending` until the next `advance()`, so the one-in-flight rule is exercised.
  - `lag_steps = n` holds replies for n advances.
  - Each step bumps `revisions.t` and replies `changed.columns = round(π·r²)` (at least 1).
  - A fake entry whose face is within `radius` of a sample is removed, listed in `removed`, and adds a
    `removed_by_edit` row.
  - With `brush_water = "fade"` and water added, it replies `water.faded_m3 = 1.0` per step, sets the stage to
    `stale`, and sets `stale_why` to `["faded"]`.
  - `radius` above `limits.radius_max` is refused `map_brush_size`.
- **`stroke_end`** closes the fake transaction. Each closed stroke and each `life_*` op pushes one fake transaction.
- **`undo` and `redo`.**
  - They pop and push fake transactions, restore removed fake entries, and bump the revisions.
  - On an empty stack they reply `map_nothing_to_undo` or `map_nothing_to_redo`.
  - A transaction flagged `big` runs as `working` with progress over `advance()`, and `cancel()` does not stop it.
- **`blank`, `generate`, `load` and `map_populate`** clear the fake history.
- **`life_place`.**
  - It adds an entry with the next ID and returns a `place` row. Every third placement's row is an expectation.
  - `fail_next = "life_place"` refuses with `map_place_refused: preview refusal`.
  - Before Add water it replies `map_dry`.
- **`life_den`** with `code` adds a den and 4 members. With `pack` it moves the den. It returns a `den` expectation row
  when `den_expect_next` is set.
- **`life_remove` and `life_move`** go by ID, and an unknown ID replies `map_life_id`.
- **`life_cover`** works like `paint`, but on cover entries.
- **`map_populate`** with entries and neither flag replies `map_populated`. `fill: true` keeps the entries and adds
  `POPULATED`. `replace: true` replaces them as before.
- **`map_heightmap()`** returns an 8×8 map with `top = x + z`, and `t` follows the revisions.
- **`map_life_catalog()`** lists at least the Veilhound (with a placeholder code), a frondgrazer and one plant.
- **`map_life_pick`** maps fake runtime IDs to entries. **`map_life_entries`** pages the fake entries.

**UI's own checks.** `map_editor_test.gd` against the fake covers:
- the tool states per stage;
- one step in flight, and samples coalesced while waiting;
- `stroke` rising per press;
- `dt_s` capped;
- undo and redo enablement and labels;
- the chunked-undo progress without Cancel;
- catalog display names, with the code identifier absent from every label;
- place, move, remove and designate a den against the fake, with their rows;
- Fill around and Replace;
- the faded Rebuild prompt;
- the heatmap image's size and its refetch on a change of `t`.

The headless shots run makes the PNG sheets above.

## 7. The map file, revisions and keys

### 7.1 What changes on disk

- **`format` stays 1. `population_intent` stays version 1.** Checkpoint 3 adds **no** field to any schema:
  - authored entries, editor IDs, dens and refused entries all already fit checkpoint 2's schema;
  - refused entries stay in the intent;
  - re-apply derives their reasons again on every load.
- Brushes change only `terrain.bin`'s content and `T#`. Paint uses existing codes (Soil, Rock).
- **New capability `population-around-v1`**, required iff `mode` is `automatic` and the intent has entries.
  - `MapMeta::refresh_keys` reads that from `population_intent` (HAND).
  - A checkpoint 2 build refuses such a map by name, instead of founding the table without the hand entries.
- The undo history, the heightmap and the route cache are never saved.

### 7.2 How a checkpoint 2 map loads

- Exactly as in checkpoint 2, with three exceptions:
  - A checkpoint 2 map with mode `automatic` **and** entries (possible only through `life_mode`) is read as `Around`.
    An expectations row, `population_mode_read`, says so.
  - Maps refused today by the `hose_reach_m` addition load again once MAP-COMPAT lands (§7.3).
  - A checkpoint 2 map's undo history starts empty (none was saved).

### 7.3 Digests and newer fields (MAP-COMPAT, `map.rs`, separate from checkpoint 3)

MAP-COMPAT (branch `map-compat`, with independent tests on `map-compat-tests` from a map saved by older code) fixes
this on its own and lands first. Its approach is its own; the plan below was this page's proposal. Each checkpoint 3
package merges main after it lands and follows what it did.


- On load, `W#` is recomputed from the **raw JSON values** of `resolved_config`, `declarations` and `water_intent` as
  read from `map.json`. `P#` is recomputed from the raw `population_intent`, with its entry lists sorted by `id` as
  checkpoint 2 defines it.
- In the session and on save, the keys stay computed from the typed values (`refresh_keys`). The map saved next is
  therefore self-consistent.
- `water.bin`'s keys are compared with the stored `W#` (`map.rs:767`), so they keep matching.

### 7.4 What bumps what

| Change | Bump |
|---|---|
| A code, unit, topology, placement or water input means something new | `format`, with a converter (plan §6) |
| A new combination with a new meaning (automatic + entries) | a required capability (`population-around-v1`) |
| A new field in an intent schema | that schema's `version` and its capability (`population-intent-v2`). Not needed in checkpoint 3 |
| A new session setting (brush, undo, checks) | nothing: it is not map content and never enters `Config` |
| A new world `Config` field elsewhere | nothing, once MAP-COMPAT lands (until then, it breaks every saved map with water) |

| Key | When it moves (checkpoint 3 additions) |
|---|---|
| `t` | each brush step, cover excepted. Undo or redo of terrain |
| `w` | an undo or redo of a water input or pours. Never by a brush |
| `water` | a brush step on wet cells, a fade, an undo of pours |
| `p` | every `life_*` op, life removed or carried by a step, an undo or redo of life, a Populate fill |

## 8. File ownership, seams and merge order

| Files | SCULPT | HAND | UI |
|---|---|---|---|
| `cubarium-voxel/src/sculpt.rs` (new), `world.rs` (`apply_batch_logged`), `editor_water.rs` (`fade_water`) | all | — | — |
| `cubarium-voxel/src/map.rs`, `map/tests.rs` | — | all (§7.1; §7.3 is MAP-COMPAT's) | — |
| `cubarium-voxel-sim/src/found/terrain_life.rs` (new) | all | — | — |
| `cubarium-voxel-sim/src/found/{intent,checks}.rs`, `found/stages.rs` (`Around`, `of_map`), `found.rs` (`Around` tries), `habitat.rs` (`Reserved`, `seed_pre_rolled_reserved`, `found_pack_at`) | — | all | — |
| `cubarium-session/src/{map_sculpt,map_undo}.rs` (new) | all | — | — |
| `cubarium-session/src/map_hand.rs` (new), `map_life.rs`, `map_checks.rs` | — | all | — |
| `cubarium-session/src/map_water.rs` | `stroke` grouping into transactions, pours undo, `stale_why`, `faded` | — | — |
| `cubarium-session/src/map_session.rs` | `Editor.{sculpt, undo, heights}`, the arms `sculpt`/`paint`/`stroke_end`/`undo`/`redo`/`brush_water`, clearing history on install, the widened busy rule | the arms `life_place`/`life_remove`/`life_move`/`life_den`/`life_cover`, the `map_state().life` keys | — |
| `cubarium-session/src/session.rs` | one line: `self.map_sculpt_poll()` beside `map_life_poll()` | — | — |
| `cubarium-godot/src/lib.rs` | the block `// --- Map sculpt and undo` | the block `// --- Map hand life` after it | — |
| `crates/cubarium/examples/map_sculpt_cost.rs` (new) | all | — | — |
| `game/ui/map_editor*.gd/.tscn`, `game/ui/map_brush.gd` (new), `game/tests/map_session_fake.gd`, `map_editor_test.gd`, `map_editor_shots.gd`, the `game/README.md` map API table (copied from this page) | — | — | all |
| `design/parameters.md` (regenerated) | its rows | its rows | — |

- **Seams, on day one.** Each sim/session package's **first commit** holds only types and signatures, with stub
  bodies, and the other merges it at once:
  - SCULPT's: `Txn`, `TerrainChange`, `LifeChange`, `WaterChange`, `UndoStack` with `record`/`clear`, `Editor.undo`,
    `ColumnShift`, `RuntimeRef`, `CellChange`.
  - HAND's: `Entry`, `PopulationIntent::{get, take, put, issue}`, `Frozen` and `freeze`'s new signature (callers
    updated), `Cause`, and the five seam functions of §4.3 as stubs (`carry_on_shift` returns every hit to remove).
- **Merge order SCULPT → HAND → UI.** SCULPT lands the engine HAND's ops record into. HAND lands its fills over it. UI
  last, against the merged binding. The `game/README.md` table follows the merged code.

## 9. Each package's own checks

The independent test-author pass writes the plan's §11 tests (a seam-crossing brush touches each cell once; undo
restores materials and intent exactly; terrain edits remove and list life; Populate keeps a designated den; a refused
authored entry survives save and load) separately. These are the implementers' own checks.

**MAP-SCULPT**
- `footprint` on a 16×16 torus at `(0, 0)`, radius 3: the column count equals the integer points in the disc. It
  crosses both seams and the corner, and a sample at `z = −1` lands on row 15. On a ring, the disc is clipped at the
  walls.
- Raise, then undo, on a small dry world: materials equal before, cell by cell. Redo gives the after state.
- On a wet world: sculpt then undo leaves the books closed (`|residual|` within checkpoint 2's closure rule).
- Bedrock is never removed, built cells are never changed, and the skip counts say so.
- Several steps of one stroke make one transaction. A different `stroke` closes it. `stroke_idle_ms` closes it at a
  command point.
- With a tiny `undo_budget_mb`: the oldest are evicted, `trimmed` counts them, and undo stops at the oldest kept.
- With a low `undo_snapshot_cells`: a snapshot transaction undoes exactly.
- Fade: the faded volume is booked, the books close, the water intent is unchanged, the stage is `stale` with
  `"faded"`, and Rebuild returns the total.
- A plant on a raised column is removed and listed. A plant in a cave under it is untouched.
- Hose-stroke undo: the total moves back by the stroke's net, within `short_m3`.
- A chunked undo replies only after its last chunk, and `cancel()` does not stop it.
- The cost example submitted as one labd job (job id in the handback, never waited on).
- The two workspace checks, and `design/parameters.md` regenerated.

**MAP-HAND**
- `freeze`'s `ids` resolve to the frozen runtime things (equal counts per kind).
- `Around` on a small ring with one designated den:
  - the den's face is unchanged;
  - the lineage has its wanted pack count, not one more;
  - no automatic stand stands on an authored plant's face.
- Place, remove and move by editor ID. An unknown ID is refused `map_life_id`. Removing a den takes its members.
- A refused entry saved and loaded is still present and is refused again with its reason row.
- `population-around-v1` is listed exactly when mode is `automatic` with entries, and a reader without it refuses by
  name.
- The automatic re-apply does not start on a `t` bump alone.
- No row message for the pack lineage contains its code identifier.
- Inline quick-check time per placement at w512, measured and reported (not asserted).
- The two workspace checks.

**MAP-UI-3**: §6's "UI's own checks", plus the PNG sheets.

## 10. For Wrysk

**Needs Wrysk** (one at a time, not as a list; none is decided here):
1. **The fallback's scope**, if WET-STROKE misses 50 ms. This page fades the water in and round the brushed region, so
   the rest stays live. The alternative is fading the whole map's water until Rebuild.
2. **Carrying life with column-shift brushes** (plan §13 item 3): delete only, or carry where HAND's moves prove
   clean. Recommend delete until HAND reports.
3. **The look of the new tools**: how the five terrain tools are grouped and marked, the size, strength and paint
   controls, undo and redo, the Life tab's picker, entry list and den marks, the heatmap view's placement and
   gradient, and a brush footprint outline on the terrain (renderer work if wanted).
4. **Whether a faded stroke reads as a fade or a pop** (the MP4). An eased water fade would be renderer-lane work.
5. **The words for Populate's two choices** when life exists ("Fill around" and "Replace" are placeholders).

**Defaults taken for Wrysk (vetoable):**
1. Blank, Generate, Load and Populate clear the undo history. Add water and Rebuild do not.
2. Hand placement needs water (`map_dry` before Add water), as Populate does.
3. Removing a den removes its pack. A brush never removes a den: it flags it for re-designation.
4. Designating a den founds a full pack there at once, so it is visible and fill-around keeps it.
5. Undo does not bring back faded water, and does not reverse where water flowed (plan §7).
6. Ctrl+Z and Ctrl+Shift+Z for undo and redo.
