---
design_status: exploration
decision_refs: []
---

# Map Editor checkpoint 2: the contract between water, life and UI

Plan: `design/map-editor-plan-2026-10-24.md` (§0 Wrysk's calls and layout D, §2 stages and revisions, §3 live water,
§4 population intent, §5 checks, §6 map file, §7 lifecycle, §11 checkpoint 2, §13 defaults taken). Form follows
`design/handoffs/map-editor-1a-contract-2026-10-24.md`. Base: main a77a4257. Three packages build against this page at
once: **MAP-WATER**, **MAP-LIFE**, **MAP-UI-2**. A change to the page is made here first and told to the other two.
Merge order **WATER → LIFE → UI**.

All session verbs keep 1a's pattern: a long or loop-side verb returns a ticket (`int`), and its reply is taken with
`take_reply` (`{state: "ready", reply: {...}}`). A reply is `{ok: true, ...}` or `{error: "<code>: words"}`. Codes are
names, never a crash. The codes in use are `map_none`, `map_busy`, `map_cancelled` and `map_loop_gone` from 1a, plus
the new ones below. `cancel()` (the existing binding) cancels any working map operation before its commit, as in 1a.
Nothing the user sees here picks a look. Every look and placement inside layout D is Wrysk's.

## 0. Plan claims checked against the code

| Plan claim | Holds? | Evidence | How this contract handles it |
|---|---|---|---|
| hydrate is not idempotent | **Holds**, and is already guarded | `hydrate.rs:569` (`aquifer_m3 += …`). Guards: `World::charge_and_hydrate` refuses held ≠ 0 (`world.rs:1800-1808`), and `prepare_gated` refuses `NotDry` (`found/stages.rs:130-138`) | Rebuild never calls W on the live world. It calls W on `World::drained()` (§1), a dry copy. |
| `pour` primes a spring even with `rain = false` | **Holds** | Doc at `poured.rs:103-108`. `PreRoll::from_standing` avoids it (`habitat.rs:127-130`, used at `found/stages.rs:241-246`) | Populate on live water uses `place_life`, which already switches to `from_standing` when the water moved. |
| The spring draws on a finite supply: the aquifer above `reentry_floor_head_m`, the Core, or the atmosphere above the stream floor | **Holds, with limits.** (1) The world has **one** spring cell (`world.rs:1170`). (2) Its stream rate is the world-wide `Config::reentry_m3_per_s` (`config.rs:143`), swelled by the weather (`water.rs:3150-3152`). (3) A head-driven seep runs at the same cell with no rate you can set (`spring_k_m2_per_s`, `water.rs:2858-2878`). (4) Raised lakes have their own feeds (`water.rs:2826-2846`) | `reentry_deliver` at `water.rs:2996-3041` | Checkpoint 2 has one spring. The rate sets `reentry_m3_per_s`. The supply sets `reentry_from_aquifer`, plus `core.enabled` where the map has a Core. The readout shows seep and stream separately, each with the supply left. |
| `AddWater` is booked as `user_in` | **Holds** | `water.rs:3312-3323` books the accepted volume. `z` and `y` out of range are refused, and `x` wraps | `RemoveWater` mirrors it (§1). The hose sends cells already normalised to the wrap. |
| The editor loop can tick water and weather with life paused ("the existing pause and step drive it") | **Does not hold** | (a) The period calls `r.sim.step()` (`session.rs:1708`), which runs the whole schedule: water, plants, animals and colony (`cubarium-voxel-sim/src/lib.rs:782-806`). (b) The binding's `pause`/`resume`/`step`/`set_speed` (`cubarium-godot/src/lib.rs:402-424`) travel as console lines (`session.rs:1030-1032`). Those lines are refused on editor runs (`session.rs:1909-1916`). (c) A water-and-weather tick does exist at world level: `World::step_with` is `water::step` (rain → `weather::step`) followed by `advance_tick` (`world.rs:2072-2081`, `water.rs:521-560`) | MAP-WATER adds `Sim::step_water()` and explicit map verbs `water_run` and `water_step` (§1). Console lines stay refused on editor maps. |
| The check worker's frozen clone is cheap because material is an `Arc` | **Half holds** | `material` is an `Arc` (`world.rs:1134`). But `free: Vec<f64>` is dense per cell (`world.rs:1135`). At w512 (512×128×512, `game/data/catalog.json`) a clone copies about 268 MB, plus the soil and the layers | Only one snapshot per purpose is in flight. Snapshots coalesce. The cost job measures the clone time. |
| A run of ticks never changes the total except by authored amounts | **Holds only under a closed budget** | Under an open budget, rain, evaporation and outlet export are external fluxes (`ledger.rs`, `Ledger::expected_stored`) | The books report the ledger residual, which counts every flux. The exact before + authored = after check is made at each authoring action, with no tick in between. |
| Populate's result can be "frozen into authored intent" and re-applied through the real placement checks | **Lossy** | The founding seeds things no edit op places: logs, litter tiles, glassfilm faces, vines, seed banks (`Seeded`, `habitat.rs:251-275`). It also sets sizes the edit stages cannot express: `PlantStage` is only Seed, Seedling or Mature (`cubarium-voxel-flora/src/edit.rs:27-35`) | The live editor world keeps the exact founded layers. Intent records entries plus `extras` (§2). A re-apply is approximate and says so in an expectation row. Exactness belongs to the checkpoint 4 `populated/` cache. |
| (1a, not in the plan) The editor saves its current world | **Becomes false once water runs** | `Editor.current.world` is an `Arc<World>` copied at install (`map_session.rs:8-12`, `:192-196`, `:263-267`). `map_save` writes that copy (`:286-306`) | Save, checks and Populate take a snapshot at a loop command point (§1, `EditorSnapshot`). `Current.world` is removed. |
| Founding checks can be called as checks | **Not yet** | `structural_refusal` (`found.rs:298`) and `water_refusal` (`found.rs:321`) are private and chained | MAP-LIFE exposes them one by one in `found::checks` (§2). |

## 1. MAP-WATER (sim + session, opus-high)

### Core (`crates/cubarium-voxel`)

- `Command::RemoveWater { x: i64, y: u32, z: u32, volume_m3: f64 }` takes free water out of one cell.
  - It is capped by the free water in that cell, and `apply` returns the amount taken as a **negative** number.
  - It books `user_in -= taken`, following the `ChargeAquifer` withdrawal convention.
  - It is refused whole, with nothing booked, for a non-finite or negative volume, or `y`/`z` out of range.
  - It keeps the active and wet sets as `add_free` keeps them. Docs go on `Command` and on `Ledger::user_in`.
- `World::drained(&self) -> World` returns the same config, material and declarations: outlet cell, `outlet_open`,
  spring cell, lake drain, lake datum and raised lakes. Every water store is zero, the ledger is the default and the
  tick is 0. `charge_and_hydrate` accepts it.
- `pub enum SpringSupply { Aquifer, Atmosphere, Core }` and
  `pub struct SpringSpec { pub at: (u32, u32, u32), pub rate_m3_s: f64, pub supply: SpringSupply }`.
  - `World::set_spring(&mut self, spec: Option<SpringSpec>) -> anyhow::Result<()>` validates the cell and the supply.
    `Atmosphere` needs `closed_water_budget`; otherwise the call is refused by name. It sets `spring_cell`,
    `reentry_m3_per_s` and `reentry_from_aquifer`, and `core.enabled`. It acts live.
    - *Changed by MAP-WATER:* every resolved config carries a `core` section, on by default (`Core::default`), and
      the Core acts only on an aquifer-fed stream (`water.rs` `reentry_deliver`). So `core.enabled` **is** the
      supply switch: `core` turns it on, `aquifer` turns it off, `atmosphere` leaves it. `Core` is never refused for
      a missing section; refusing it would leave every default map unable to choose `aquifer`.
  - `World::spring_report(&self) -> Option<SpringReport>`, where
    `SpringReport { at, rate_m3_s, supply, supply_left_m3, floor_head_m, seep_m3_s, stream_m3_s }`, is read-only.
    `supply_left_m3` is the store less its floor: the aquifer above `reentry_floor_head_m`, the atmosphere above
    `stream_floor_m3`, or the Core's reservoir.
- `World::books(&self) -> Books { total_m3, free_m3, pore_m3, aquifer_m3, reservoir_m3, atmosphere_m3, cloud_m3,
  expected_m3, residual_m3, displaced_out_m3 }` is a read-only pass.
- `World::check_raised_lake(&self, lake: &RaisedLake) -> anyhow::Result<raised::Extent>` is a read-only wrapper over
  `checked_extent`.
- `World::declaration_problems(&self) -> Vec<DeclarationProblem { name: String, cell: Option<[u32; 3]>, why: String }>`
  is read-only. MAP-LIFE turns its results into check rows.
- `map::apply_authored(world: &mut World, a: &Authored) -> AuthoredApplied { added_m3, withdrawn_m3, short_m3 }`
  replays the authored water after W.
  - Each positive pour is an `AddWater` into its cell, continuing up the same column while the cell refuses. Whatever
    is still left goes into the aquifer with `ChargeAquifer`.
  - Each negative pour is a `ChargeAquifer` withdrawal, capped by the aquifer.
  - `short_m3` is any withdrawal the aquifer could not cover, and it becomes a check error.
  - The total changes by exactly `net_m3 + short_m3` (*corrected by MAP-WATER*: `short_m3` is the positive,
    uncovered part of a negative pour, which never left; `net − short` had the sign wrong).
- Map file additions are in §4.

### Sim (`crates/cubarium-voxel-sim`)

- `Sim::step_water(&mut self)` is exactly `water::step` plus `advance_tick` on the Sim's world, with the Sim's water
  thread count. That means rain, weather, evaporation, substeps, drain, table, spring and outlet.
  - It runs no flora, fauna or colony system and does not reconcile the animal layer.
  - It drops any `LaggedWorld` copy so that an overlapped tick can never read a stale copy.
- `found_map`: when `water.bin` matches the map's `T#` and `W#` (§4), install that water instead of calling
  `prepare_water`. Otherwise call `prepare_water`, then `map::apply_authored`. `WaterInputs` keeps its fields.

### Session (`crates/cubarium-session`, new `src/map_water.rs`, plus the sections of shared files in §5)

- **Stages** in `map_state().water.stage`:
  - `"dry"`: no water.
  - `"preparing"`: Add water or Rebuild is working.
  - `"live"`: the water was prepared from the current water inputs.
  - `"stale"`: the inputs that need a Rebuild changed since. The water is still shown and still runs, and the UI offers
    Rebuild.
- **The seam MAP-LIFE builds on.** WATER's first commit holds only these types and signatures, with stub bodies, so
  that LIFE can merge that commit on day one:
  - `pub(crate) struct Revisions { pub t: u64, pub w: u64, pub p: u64, pub water: u64 }` lives in `Editor`.
    - These are session counters. They never reset within a session; a whole-map install (blank, generate, load) bumps them all, and a worker's install bumps what its commit changed (`install_editor_world`'s `bump`).
    - `t`: terrain (blank, generate, load; brushes later).
    - `w`: any change to water intent.
    - `water`: the water epoch, bumped by Add water, Rebuild, hose, drain, spring, outlet and every water install. Ticks
      do **not** bump it.
    - `p`: owned by LIFE.
  - `pub(crate) struct EditorSnapshot { world: World, flora: Flora, fauna: Fauna, meta: MapMeta, revisions: Revisions,
    prepared: Option<Arc<WaterPrepared>>, tick: u64 }`, sent as `ToSim::EditorSnapshot(Sender<Result<EditorSnapshot,
    String>>)`. It is taken at a command point and never while another snapshot is building.
  - `Editor.water.prepared: Option<Arc<WaterPrepared>>`, set by Add water and Rebuild.
  - `Loop::install_editor_world(&mut self, world: World, flora: Flora, fauna: Fauna, keep_run: bool, bump:
    Revisions)` is the one way a worker's result replaces the editor world. It calls `install_mode(.., editor = true)`.
    *Changed after LIFE's review:* `bump` is what the caller's commit changed, added to the counters (§4: Add water
    `w` + `water`, Rebuild `water`, Populate `p`, a re-apply nothing). A whole-map install (blank, generate, load)
    still bumps them all.
  - `Editor::pause_water_for(op) -> RunWas` and `restore_run(RunWas)` are used around Rebuild and Populate.
- **Period**: if `r.editor`, the period calls `r.sim.step_water()`, else `r.sim.step()`. An editor run steps only
  while `water_run` has set it running, and only at stage `live` or `stale`. Console lines stay refused on editor maps.
- **Busy rule**: while Add water, Rebuild or Populate is working, the water edits below and terrain operations reply
  `map_busy`, and water is paused. Checks are unaffected.
- `map_save` builds its world from `EditorSnapshot`.
  - It writes the intent and digests (§4), and writes `water.bin` when the stage is `live`.
  - At `stale` it omits `water.bin`, because the water no longer matches the inputs.
- `map_load` loads the map's water when `water.bin` matches.
  - If it does not match and `water_intent.prepared` is set, the load runs a Rebuild inside its own op, shown in the
    load's progress.
  - A dry map loads exactly as in 1a.

| Binding (GDScript) | Session | Spec in | Reply |
|---|---|---|---|
| `map_add_water(spec: Dictionary) -> int` | `Session::map_add_water(&Value) -> u64` | `{}` (reserved: `water_every?`) | `{ok, water}`. Refusals: `map_wet` (already has water: use Rebuild), `map_none`, `map_busy`. Progress: op `"add_water"`, labels `"Charging the stores"`, `"Settling the water"`, `"The opening pour"` |
| `map_rebuild_water() -> int` | `map_rebuild_water() -> u64` | — | `{ok, water, applied: {added_m3, withdrawn_m3, short_m3}}`. Steps: drain a copy, run W, run `apply_authored`, swap in on success. The editor world's layers come back empty (LIFE re-applies them, §2). Op `"rebuild_water"` |
| `map_edit(cmd: Dictionary) -> int` | `map_edit(&Value) -> u64`, a dispatcher in `map_session.rs` (`Loop::map_edit`) that runs at a loop command point, sent as `ToSim::MapEdit(Value, Sender)` | the ops below | per op |

`map_edit` ops (WATER):

- `{op: "hose", at: [x,y,z], volume_m3, stroke: int}`
  - `at` is the **void** cell, which the UI computes as `free_pick().cell` plus the normal of `face`.
  - The session normalises the cell to the wrap and pours, continuing up the column while the cell refuses.
  - The UI sends the volume accrued since its last send, `hose_m3_s × seconds`. This works paused or running.
  - Reply: `{ok, accepted_m3, books}`.
- `{op: "drain", at, volume_m3, stroke}` takes from the wet run at and above `at`, top first, with `RemoveWater`.
  Reply: `{ok, removed_m3, books}`.
- `{op: "spring", at: [x,y,z] | null, rate_m3_s?, supply?: "aquifer"|"atmosphere"|"core"}` acts live.
  Reply: `{ok, spring}`. Refusals: `map_cell`, `map_supply`.
- `{op: "outlet", open: bool}` acts live.
- `{op: "water_table", head_m}`, `{op: "lake_level", y: int | null}` and
  `{op: "raised_lake", action: "add"|"remove", at, level_y, sealed, feed_m3_per_s}` change the inputs that need a
  Rebuild. The stage becomes `stale` and the reply is `{ok, stale: true}`. A raised lake is checked on the current
  terrain at once and refused by name (`map_raised_lake: …`).
- `{op: "water_run", running: bool, speed?: float}` and `{op: "water_step", ticks: int}` reply `map_dry` when there is
  no water.
- `stroke` is reserved for checkpoint 3's undo grouping and stored with nothing else in checkpoint 2.

Blank and Generate gain an optional `keep_water: bool` (default `false`, which makes a new map as in 1a).

- With `true`, the water intent is kept. Declarations are checked on the new terrain, and invalid ones become check
  rows.
- The stage becomes `stale`, so the new terrain is dry and Rebuild is offered. This is plan §13's default: fade the
  water and offer Rebuild.
- Population intent is cleared, and its count goes to "removed by edits" (Wrysk's call 4).

`map_state()` keeps all of 1a's keys and adds `revisions: {t, w, p, water}` and:

```
water: {stage, running, speed, tick, hose_m3_s,                  # hose_m3_s: the session default, a registry row
  books: {total_m3, free_m3, pore_m3, aquifer_m3, reservoir_m3, atmosphere_m3, cloud_m3,
          authored_net_m3, expected_m3, residual_m3, displaced_out_m3, as_of_tick,
          last: null | {action, before_m3, authored_m3, after_m3, closed: bool}},
  spring: null | {at, rate_m3_s, supply, supply_left_m3, floor_head_m, seep_m3_s, stream_m3_s, empty: bool},
  outlet: {at, open},
  inputs: {water_table_head_m, lake_level_y, raised_lakes: [{at, level_y, sealed, feed_m3_per_s, valid, why}]},
  water_bin: "none" | "loaded" | "rebuilt"}
```

The books are refreshed after every authoring action, and at most every `books_refresh_ms` (a registry row) while
running.

- `last.closed` is `|before + authored − after| ≤ 1e-9 · max(1, total)`.
- `authored_net_m3` comes from the intent, **not** from `ledger.user_in`, because `charge_and_hydrate` resets the
  ledger (`world.rs:1833`).

**Cost measurement (plan §3).** WATER submits it as **one labd job** on the 5090 lane, running a headless example
`crates/cubarium/examples/map_water_cost.rs` at w512 on the editor's own path. The job records:

- ms per `step_water` tick: quiet, during a hose stroke, and after a lake is pushed by an `apply_batch` raise;
- a radius-8 `apply_batch` on wet terrain, end to end to the picture (the soil column rebuild, the feed, and the
  renderer's `refresh_terrain`/picking mask);
- the renderer's water refresh;
- one `EditorSnapshot` clone.

Output goes to `runs/map-water-cost-2026-10-24/` (JSON plus a short summary). WATER submits the job and hands back
the job id. It never waits on the job. The bar (≤ 20 ms quiet tick, ≤ 50 ms wet stroke) is checked by the parent.

**WATER's own checks** (the test-author pass writes §11's separately):

- `RemoveWater`: the cap, the sign and the booking; a malformed volume books nothing.
- `drained()`: zero in every store, the same `terrain_hash`, and `prepare_water` accepts it.
- `apply_authored`: the total changes by exactly `net − short`.
- `water.bin`: it round-trips, and a mismatched `W#` is ignored.
- `W#` changes on a declaration and not on a tick.
- A session test that `water_run` advances the world tick while the fauna/flora clocks and body counts stay put.
- The two workspace checks, and `design/parameters.md` regenerated for the new rows.

### What MAP-WATER built beyond the lines above (for LIFE and UI)

- `map_session::take_snapshot(&to_sim) -> Result<EditorSnapshot, String>` is the worker-side call. `EditorSnapshot`
  also carries `stage` (the water stage at the snapshot; `map_save` writes `water.bin` only at `live`).
- `MapJob`, `MapJob::progress` and `Session::begin_map` are crate-visible, and `Editor`'s fields are `pub(crate)`,
  for the sibling session modules. `Editor.exec` keeps the run parameters `install_editor_world` installs with.
- `Loop::map_edit` dispatches on `op`: the WATER ops go to `map_water`, and LIFE's arm goes beside them.
- The hose and the session's books refresh are `[world.map_editor] hose_m3_s` and `books_refresh_ms` (registry
  rows). `save_map` leaves that section out of `map.json` at its default, so a dry, lifeless map stays 1a-readable.
- Add water also replays the authored water (a `keep_water` map's pours), as Rebuild does.
- `drain` falls back to the wet run under `at` when `at` itself is dry (a pick on the water's surface).
- Water edits are refused `map_busy` while Add water, Rebuild, Populate or a terrain operation works, not during
  a save.
- `found_map`'s water branch places life directly on the loaded or rebuilt water (`place_life`), without the
  founding loop's structural and lake gates; the 1a path (no water intent) is unchanged.
- New core API: `map::{load_water_why, load_meta, drained_with}`, `MapMeta::{water_key, refresh_keys}`,
  `Declarations::of`, `World::spring_supply`.

## 2. MAP-LIFE (sim + session, opus-high)

### Sim (`crates/cubarium-voxel-sim`, new `src/found/intent.rs` and `src/found/checks.rs`)

- `pub enum Population { Automatic, None, Authored(Box<PopulationIntent>) }` stays `non_exhaustive`. `Eq` is dropped,
  because intent holds `f64`.
  - `place_life_judged` with `None` places nothing.
  - With `Authored`, it applies the entries through the real checks, and places no others in checkpoint 2.
  - `found_map` follows the map's `mode`: `none` → `None`, `automatic` → `Automatic`, `authored` → `Authored`.
    Refusals are reported by name (plan §6.3). *(LIFE, from the code:)* a map with no `population_intent` (every 1a
    map) founds `Automatic`, as 1b's New world does; a `P#` that does not match is `MapRefusal::Population`.
  - *(LIFE, from the code:)* the acceptance verdict judges `Automatic` only. `Authored` is always `Founded`: its
    refused entries are in `FoundedTerrain::refused` and `found_map`'s warnings, and the acceptance check on what was
    placed is in `seeded.acceptance` (Wrysk's call 1: checks flag problems, never refuse).
- `intent::PopulationIntent` (the schema is in §4) with these functions:
  - `freeze(world: &World, flora: &Flora, fauna: &Fauna, next_id: &mut u64) -> PopulationIntent` writes every stand,
    cover patch, body, clutch and pack den as entries with new editor IDs, and writes everything no edit op can place
    as `extras`.
  - `apply(world: World, layers: &LayerConfig, intent: &PopulationIntent, watcher: &dyn FoundingWatch) ->
    Result<Applied, Cancelled>` with `Applied { world, flora, fauna, ids: BTreeMap<u64, RuntimeId>, refused:
    Vec<Refusal { id: u64, kind: &'static str, reason: String }>, approximate: usize }` places each entry through
    `place_plant`, `place_body` or `paint`. *(LIFE, from the code: the world is moved in and handed back, so a w512
    re-apply does not clone 268 MB; a stop from the watcher is `Err(Cancelled)`.)*
    - Plants and cover go first (bodies and eggs read them). Then dens, each as a `Group::New` placement of an adult
      member of its pack, moved on to its own spot after. Members follow with `Group::Join(<runtime pack>)`, then
      eggs, then riders (they need their hosts). A den with no adult member is refused, and so are its members.
    - Refused entries **stay** in the intent.
    - `approximate` counts the entries placed at the nearest stage the edit API offers.
  - `digest(intent: &PopulationIntent) -> String` is `P#` (§4).
  - `parse(&serde_json::Value) -> Result<PopulationIntent, String>` refuses an unknown lineage, species or version by
    name.
- `checks` module:
  - `pub enum Tier { Quick, Background }` and `pub enum Group { Errors, Expectations, Removed }`.
  - `pub struct CheckRow { pub tier, pub check: String, pub group, pub message: String, pub at: Option<[f64; 3]>,
    pub subject: Option<Subject { editor_id: Option<u64>, lineage: Option<String>, species: Option<String> }> }`.
  - `pub fn quick(world: &World) -> Vec<CheckRow>`: `declaration_problems`, books closed, `displaced_out` > 0, and lake
    and pool sizes against the recipe's bar (`water_refusal`'s reading, without a settle when the water is live).
  - `pub fn background(world, flora, fauna, layers, counts: [usize; Founder::COUNT], watch: &dyn CheckWatch,
    post: &mut dyn FnMut(CheckRow)) -> Result<(), Cancelled>` runs the walk route, dark food, terrain food, founding
    faces per lineage, and acceptance (skipped with an expectation row when no life is placed).
  - `trait CheckWatch: FoundingWatch { fn check(&self, name: &str, k: usize, of: usize) {} }`.
  - The `found.rs` gates become callable one by one. Their chained use in `founding_loop` does not change.

### Session (new `src/map_life.rs` and `src/map_checks.rs`)

- **Populate**:
  1. Needs stage `live` or `stale` (`map_dry` otherwise). Needs `replace: true` when the intent already has entries
     (`map_populated`). Fill-around is checkpoint 3.
  2. Pauses water, then takes an `EditorSnapshot`.
  3. A worker runs `place_life(&snap.world, &snap.prepared, &Automatic, layers, counts, tries, watcher)`, with
     progress mapped from the founding watcher.
  4. On `Founded`: `freeze`, then mode `authored` and `P` bumped. At a command point, if `t`, `w` or `water` moved
     since the snapshot, the result is dropped with `map_stale`. Otherwise `install_editor_world(founded…)`, and the
     run state is restored.
  5. On `Refused`/`Rejected`: an error reply, and the reasons become check rows.
- **Re-apply** runs `apply` on the editor world. It starts by itself after a Rebuild commit, and after a load whose
  water is live, whenever the intent has entries. On a dry map the intent is kept and shown as "not applied until water
  is added".
- **The check worker.**
  - It owns one thread for each run, plus a single pending request.
  - **Quick tier**: about `checks_debounce_ms` (a registry row) after any revision change. It takes a snapshot and runs
    `quick`.
  - **Background tier**: by itself after `checks_background_debounce_ms` with no revision change, and at once on
    `map_checks_run` (§6 item 5).
  - Each row is tagged with the snapshot's `revisions` and `tick`.
  - A new run of the same tier replaces that tier's rows when it posts them.
  - A row whose revisions differ from the current ones is kept and marked `current: false` ("out of date"). It is never
    shown as current.
  - Cancel sets the watcher's `go_on` to false (`habitat.rs:558-571`). Rows posted before the cancel stay.
  - Water ticks do not make rows stale. Rows say `as_of_tick` (§6 item 2).

| Binding (GDScript) | Spec / args | Reply / returns |
|---|---|---|
| `map_populate(spec: Dictionary) -> int` | `{replace?: bool, counts?: {<founder code name>: n}, tries?: int}` | `{ok, placed: {plants, animals, dens, cover, extras}, life}`, or `{error, refused?: [str], rejection?: {check, …}}`. Op `"populate"`, using the founding's phase labels (`founding.rs:61-72`) |
| `map_life_apply() -> int` | — | `{ok, applied, refused: [{id, kind, reason}], approximate}`. Op `"apply_life"` |
| `map_edit({op: "life_mode", mode: "none"\|"automatic"\|"authored"})` | — | `{ok, mode}` |
| `map_checks_run() -> int` | — | `{ok, run}` at once. If a run is in flight, it is cancelled and replaced |
| `map_checks_cancel() -> void` | — | — |
| `map_checks() -> Dictionary` (never waits) | — | `{revisions, quick: {state, as_of_tick}, background: {state, run, progress, phase, label, error}, rows: [Row]}` |

`map_state()` adds:

- `life: {mode, applied: bool, entries: {plants, animals, dens, cover, extras}, refused: int, approximate: int}`;
- `checks: {errors, expectations, removed, running: bool, progress, label}`.

The badge counts `checks.errors`. Background `state` is one of `"idle"`, `"running"`, `"done"`, `"cancelled"` or
`"failed"`.

A `Row` is `{id, tier: "quick"|"background", check, group: "errors"|"expectations"|"removed", message,
revisions: {t, w, p, water}, as_of_tick, current: bool, at?: [x, y, z] (voxels, for free_set_focus),
subject?: {editor_id?, lineage?, species?}}`. `id` is `"<check>:<subject or index>"`, stable across runs of the same
check. Check names: `declaration`, `books`, `displaced_out`, `lake_size`, `walk_route`, `dark_food`, `terrain_food`,
`founding_faces`, `acceptance`, `placement_refused`, `populate_refused`, `authored_short`, `reapplied_approximately`,
`removed_by_edit`.

The UI learns of progress, completion, cancel and staleness by polling `map_state()`, `map_checks()` and its tickets.
Completions that have no ticket also emit a notice in `take_notices`, with kind `map_water`, `map_life` or
`map_checks`: an automatic re-apply, or the Rebuild a load starts.

**As built by LIFE (from the code):**

- Results reach the world at the loop's command point through `Loop::map_life_poll` (called once per loop pass in
  `Loop::advance`), not a `ToSim::MapLife` message: a worker leaves its result in `Editor.life`, and the poll commits
  it, starts the automatic re-apply and schedules the check worker. `map_life.rs` and `map_checks.rs` are child
  modules of `map_session.rs`, so they reach the editor's operation state without widening it.
- The automatic re-apply starts when the water steps (`live`/`stale`), the editor layers are empty and the intent has
  placeable entries, once per `t`. It pauses the water like Populate and announces itself with a `map_life` notice.
- `install_editor_world` (WATER's seam) bumps every revision, so a Populate or re-apply commit also moves `t`, `w` and
  `water`, not only `p` as §4's table says. Rows go out of date and rerun; nothing else depends on it. For WATER/parent
  to settle.
- Timings are `map_life.checks_debounce_ms` (250), `map_life.checks_background_debounce_ms` (1500) and
  `map_life.populate_tries` (3), in `cubarium_voxel_sim::found::checks::EditorLifeConfig` and `design/parameters.md`.
- Extra keys: `map_state().life` adds `removed` and `waiting_for_water`; `map_checks().background` adds `as_of_tick`.
  An extra check name, `population_intent`, reports a map whose intent cannot be read (the editor then holds none).
- `map_edit({op: "life_mode"})`: the arm is `map_life::life_edit(&mut lock(&self.shared.editor), cmd)`, for WATER's
  `Loop::map_edit` dispatcher.

**LIFE's own checks:**

- `freeze` then `apply` on a small ring keeps the entry counts, and refusals stay in the intent.
- `P#` is stable when entries are reordered.
- A forced revision bump marks rows `current: false`.
- A cancel stops within one check.
- `found_map` with mode `none` places nothing.
- The two workspace checks.

## 3. MAP-UI-2 (Godot, opus-high)

- **Water tab**: Add water and Rebuild (Rebuild prominent when `stage == "stale"`), run/pause and speed, the books
  readout (total, authored net, residual, `displaced_out`, the last action's closure), the spring (rate, supply, supply
  left, seep and stream), outlet open, water table, lake level, and a raised-lake list with each lake's validity.
- **Life tab**: mode (none / automatic / authored), Populate (asks before `replace`), progress and Cancel, entry
  counts, the refused and approximate counts.
- **Checks tab**: Run checks, progress and Cancel, rows grouped as errors / expectations / removed by edits,
  out-of-date marking, and fly-to (`view.free_set_focus(Vector3(at))`).
- **Bottom bar**: tool icons for hose, drain and spring in the tool row, which is today's `TOOLS["Water"]` chips. They
  are enabled when the Water stage is shown and the water stage is not `dry`. The brush-size slider stays disabled.
  Hose and drain send `map_edit` each poll while pressed, using `free_pick()`. Spring places at the pick.
- The show-panel badge adds `map_state().checks.errors` to its notice count.
- Add the new methods to `METHODS` in `map_editor.gd`, so that the real binding is used only once all of them exist.
- Built from today's neon components. Icons, placement and wording inside layout D are reported to Wrysk as
  `map_editor_shots.gd` PNG sheets, never decided.

**Fake session** (`game/tests/map_session_fake.gd`), the behaviour the UI tests drive:

- `map_add_water`: works through `advance()`, as 1a does. It then sets `water.stage = "live"`,
  `books.total_m3 = 100.0`, `authored_net_m3 = 0`, and `revisions.water += 1`.
- `map_rebuild_water`: total = 100 + authored net, and the stage becomes `live`.
- Hose: accepts the whole volume, and `authored_net_m3` and the total grow by it.
- Drain: removes up to what the fake holds (`removed_m3` ≤ the total).
- Spring:
  - While running, `advance(dt)` lowers `supply_left_m3` by `rate × dt` until it reaches zero.
  - At zero, `empty` is true and `stream_m3_s` is 0.
- `water_table`, `lake_level` and `raised_lake` set `stale`. A `raised_lake` with `level_y < 0` is refused with
  `map_raised_lake: level`.
- `water_run`/`water_step`: `map_dry` before Add water.
- `map_populate`:
  - It works and fills `life.entries`, and sets mode `authored`.
  - With entries already present and no `replace`, it replies `map_populated`.
  - `fail_next` produces an error reply with `refused`.
- `map_checks_run`:
  - `progress` rises through `advance`.
  - It posts one row in each group, the error row with `at`.
  - `map_checks_cancel` produces `cancelled`.
  - Any later `map_edit` that bumps a revision marks those rows `current: false`.
- `cancel()`: the pending op fails with `map_cancelled`.

**UI's own checks:** `map_editor_test.gd` against the fake covers each tab's controls, the tool icons' enabled state,
the books text, Populate and checks progress with cancel, the out-of-date marking, and the badge count. A headless
shots run captures the Water, Life and Checks tabs as labelled PNG sheets.

## 4. The map file, revisions and keys

- **`format` stays 1.** The new content is gated by capabilities. Each schema carries `version: 1`. A change in the
  meaning of an existing field bumps `format` with a converter (plan §6). New optional fields are skipped when absent,
  so a dry, lifeless map saved by checkpoint 2 is readable by 1a.
- `required_capabilities` adds `"water-intent-v1"` iff `water_intent` is present, and `"population-intent-v1"` iff
  `population_intent` is present. A 1a build refuses such maps by name (`map.rs:160-165`). WATER removes 1a's refusal
  of non-empty intent and digests (`map.rs:195-209`) and validates them instead.
- **`water_intent`** (WATER; typed `map::WaterIntent`):
  `{version: 1, prepared: bool, authored: {net_m3, pours: [{cell: [x,y,z], m3}]}}`.
  - Pours are net per cell, signed, and sorted by cell.
  - Every other water input stays where 1a put it: `resolved_config` (water table `initial_aquifer_head_m`, spring rate
    and supply, raised lakes, climate, recipe inventory) and `declarations` (outlet, `outlet_open`, spring cell, drain,
    lake datum).
  - `save_map` now takes `resolved_config` and `declarations` **from `meta`**, not from the world, because a stale input
    lives in `meta` until Rebuild. They are still validated against the shape.
  - New signature: `save_map(dir, terrain: &World, meta: &MapMeta, thumb: Option<&[u8]>, water: Option<&World>)`.
  - `load_map` is unchanged, and returns dry. New: `load_water(dir, &MapMeta, &World) -> Result<Option<World>>`.
- **`water.bin`** (optional). `map.json` names it: `water_bin: {encoding: "postcard-zstd-water-v1", digest (SHA-256
  of the file), terrain_digest, water_digest, tick}`. The content is
  `WaterState {schema: 1, free: [(cell index u32, f64)] sparse, soil (pore buckets), pipe_flow (the virtual pipes'
  saved discharges, added by MAP-WATER: they are world state), aquifer_m3, reservoir_m3,
  atmosphere_m3, cloud_m3, outlet_open, weather, ledger, tick}`. It is ignored, and W is rebuilt from intent keeping the
  total, when the digest, either key or the decode fails. It needs no capability, because an older reader skips the
  file.
- **`population_intent`** (LIFE's schema; `map.rs` keeps it as `Option<serde_json::Value>`):
  - Top level: `{version: 1, mode: "none"|"automatic"|"authored", next_id, counts: null | {<founder code name>: n},
    source: null | {placement_seed, terrain_digest, water_digest, tick}, dens, animals, plants, cover, extras}`.
  - `dens: [{id, lineage, face: [x,y,z]}]` (the den's `id` is its pack's editor ID).
  - `animals: [{id, lineage, stage: "adult"|"juvenile"|"egg"|"rider", at: {face: [x,y,z]} | {aloft: [x_m,y_m,z_m]},
    heading_rad, fullness | null, pack | null}]`.
  - `plants: [{id, species, face, stage: "seed"|"seedling"|"mature", wood_frac | null}]`.
  - `cover: [{id, species, faces: [[x,y,z]…], amount}]`.
  - `extras: [{id, kind, face, …}]`.
  - Lineages and species are written by their code names.
  - Absent when mode is `none` with no entries.
- **Editor IDs** are `u64 > 0`, unique across every kind within a map, and never reused (`next_id`). They are stable
  across save and load. Runtime IDs map to editor IDs in the session (`Applied.ids`) and are never saved.
- **Digests** (lowercase SHA-256 hex):
  - `T#` = `terrain_digest`, exactly as 1a defines it.
  - `W#` = `water_digest` = SHA-256(`b"cubarium-map-water-v1\0"` ‖ `serde_json::to_vec(&(resolved_config,
    declarations, water_intent))`). It is null when `water_intent` is absent.
  - `P#` = `population_digest` = SHA-256(`b"cubarium-map-population-v1\0"` ‖ `serde_json::to_vec(&intent)`), with
    entries sorted by `id`. It is null when absent.
  - `map.rs` verifies `W#` on load. LIFE verifies `P#` after `parse`.

| Key | What it digests | When it changes |
|---|---|---|
| `T#` / session `t` | shape plus the material grid | blank, generate, load (brushes and erode in 3–4) |
| `W#` / session `w` | `resolved_config`, declarations, water intent | Add water (`prepared`), hose, drain, spring, outlet, water table, lake level, raised lake. Not by ticks or Rebuild |
| session `water` | an epoch, not a digest | every water install and every water authoring action. Not by ticks |
| `P#` / session `p` | population intent | Populate commit, `life_mode`, a whole-map replace clearing it (hand edits in 3). Not by re-apply |

| Derived thing | Keyed by |
|---|---|
| `water.bin` | `T#`, `W#` |
| live prepared water (`stage live` vs `stale`) | `t`, plus the Rebuild-needing subset of `w` |
| check rows | `t`, `w`, `p`, `water` (plus `as_of_tick`, informational) |
| Populate result before commit | `t`, `w`, `water` at its snapshot |
| `populated/` cache (checkpoint 4) | `T#`, `W#`, `P#`, a derivation version |

A 1a map (no intent, no `water.bin`) loads as stage `dry` and mode `none`, with `W#` and `P#` null, exactly as in 1a.

## 5. File ownership

| Files | WATER | LIFE | UI |
|---|---|---|---|
| `cubarium-voxel/src/{world,water,ledger,raised}.rs`, `map.rs`, `map/tests.rs` | all | — | — |
| `cubarium-voxel-sim/src/lib.rs` (`step_water`) | all | — | — |
| `cubarium-voxel-sim/src/found/stages.rs` | `WaterInputs`; `found_map`'s water branch | `Population`, `place_life*`, `found_map`'s population branch | — |
| `cubarium-voxel-sim/src/found/{intent,checks}.rs`, `found.rs` gate exposure | — | all | — |
| `cubarium-voxel-{flora,fauna}/src/edit.rs` | — | read-only enumeration helpers only, if needed | — |
| `cubarium-session/src/map_water.rs` | all | — | — |
| `cubarium-session/src/{map_life,map_checks}.rs` | — | all | — |
| `cubarium-session/src/map_session.rs` | `Editor` water fields, `Revisions`, `EditorSnapshot`, the `map_edit` dispatcher, save/load, `keep_water`; removes `Current.world` | adds `Editor.life`/`Editor.checks` (one field each), its dispatcher arm, and its `map_state` keys | — |
| `cubarium-session/src/session.rs` | `ToSim::{MapWater, MapEdit, EditorSnapshot}` arms, the period's editor step | `ToSim::MapLife` arm (or an arm in `Loop::map_edit`) | — |
| `cubarium-godot/src/lib.rs` | a block after `map_list`: `// --- Map water` | the next block: `// --- Map life and checks` | — |
| `crates/cubarium/examples/map_water_cost.rs` | all | — | — |
| `game/ui/map_editor*.gd/.tscn`, `game/tests/map_session_fake.gd`, `map_editor_test.gd`, `map_editor_shots.gd`, the `game/README.md` map API table (copied from this page) | — | — | all |
| `design/parameters.md` (regenerated) | its rows | its rows | — |

## 6. Defaults taken for Wrysk (vetoable)

These were open on the first draft. They have conventional answers, so they are taken as defaults and told to Wrysk,
who may veto any of them.

1. **Populate on a map that already has life** asks to replace everything, because filling around existing life is
   checkpoint 3.
2. **Running water does not make check rows out of date.** Rows say "as of tick N"; only authoring makes them stale.
   Otherwise every lake-size row would go out of date on every tick while water runs.
3. **Re-applying saved life is approximate** until checkpoint 4's populated cache: it re-places plants and animals
   through the edit tools at the nearest stage they offer, so sizes and the founding's extras (logs, litter,
   glassfilm, seed banks) are not exact. The live editor world stays exact until a load. An expectation row says so.
4. **Hose and spring.** The hose rate default is a session setting (a registry row) and the UI offers a few multiples
   of it. One spring per map, with supply aquifer / atmosphere / Core (Core only where the map has one).
5. **Background checks start by themselves** `checks_background_debounce_ms` (a registry row) after the last revision
   change, as plan §5 says, and also at once from "Run checks". A new revision change cancels a background run in
   flight and restarts the debounce. (Wrysk's call 1: "if the founding checks could run in real time as you place
   things that would be way better.") This replaces §2's "only on `map_checks_run`".
