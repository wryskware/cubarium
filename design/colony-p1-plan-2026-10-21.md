---
design_status: exploration
last_reviewed: 2026-10-21
decision_refs: []
---

# Colony P1, the first playable slice: build plan for Thu 2026-10-22 → Sun 2026-10-25

P1-PLAN slices the roadmap's P1 (`design/colony-sim-roadmap-2026-10-19.md` §5 P1) into packages for
about four days of parallel work. It is a plan and a recommendation. It decides nothing that is
Wrysk's: §8 holds his five questions, one at a time, in blocking order.

Paths are shortened: `colony/` means `crates/cubarium-voxel-colony/src/`, `fauna/` means
`crates/cubarium-voxel-fauna/src/`, `flora/` means `crates/cubarium-voxel-flora/src/`, `voxel/` means
`crates/cubarium-voxel/src/`, `sim/` means `crates/cubarium-voxel-sim/src/`, `session/` means
`crates/cubarium-session/src/`, and `gpu/` means `crates/cubarium/src/sink/gpu/`. Line numbers are main
at `aa3e741c`.

## Wrysk's calls this rests on

- **Q1 (2026-10-19).** Colonists are real animals in the sim plus a jobs system. The first slice aims
  at 1–2 dozen; the count should grow toward ~100 (scale lane SC5).
- **Q2.** Colonists are about 1 m and 8 voxels tall: humanoid settlers. The look is his.
- **Q3.** P1 runs on today's wide world (80 × 12 m), with as many colonists as the strip comfortably
  carries: "enough to get a sense".
- **Q4.** Readable local damage with costly recovery. A lost species stays lost.
- **Q6.** Dig and build in single 0.125 m voxels, batched.
- **Engine lessons 1–3.**
  - One terrain change record, with a dig order applied as one batch.
  - Built walls, floors and doors are new terrain materials, each declaring its water behaviour.
  - Workstations and stores are entities pinned to a cell, with a per-chunk index of points of interest.
  - The bevy ECS holds the colony layer.
- **Q9.** A Timberborn-style free camera, smooth and antialiased, with today's edge rules.
- **A leaning on square maps (2026-10-21), not a decision.** "my guess is that we'll want to keep all
  three generators": the central massif, the crater round a lake and the tilted plateau that SC2-STUDY
  builds tonight. This plan treats them as three map types, one per world (each asteroid is its own
  micro world).
- **Defaults he didn't veto.** Indirect control (designations). No eco-health score or forecast meter.
- **Standing rules.**
  - Every colony number is a serde field with a registry row.
  - Tests come from a separate `test-author` pass.
  - Runs go through labd.
  - Worlds start fresh, and saves are never migrated.
  - The ambient display's defaults don't change.
  - Behaviour comes from a world that makes it pay, never from a scripted punishment or a score.
- **Quota (2026-10-21).** Claude may be spent in full Thursday to Sunday. Codex is free for well-scoped
  implementation, one effort above the Opus tier the work would get. Opus keeps new work, judgment
  calls and new UI.

## 0. Summary

**The shape.**
- The colony boundary already plans each colonist's job from a frozen view and applies the results in
  one serial lane (`colony/lib.rs:314-387`).
- P1 adds a **commit between ticks**. Writes to the world, the plants and the stores land there, and
  terrain edits flush there once a period.
- **Items carry the sim's own stock**: organic, mineral and energy; cells; cubic metres. They never
  carry kilograms.
- **Every job is its own module** on one dispatcher. Two job packages can then run side by side.
- **Two new voxel materials**: a wall and a door.
- **Godot** gets a colony mode on the free camera: tools, drag boxes, a colonist bar and a patch panel.
- **The renderer** gets a marks pass for designations and blueprints.

**Slices (details in §3):**

| Slice | Lane | Depends on | Check |
| --- | --- | --- | --- |
| CORE | Opus, effort xhigh | COLONIST-BODY merged | test-author; 1 vs 12 threads equal; labd quick: colonists route across the ring |
| MAT-BUILT | Opus high | — | test-author (water, flora, view codes); look stills for §8 Q3 |
| FLORA-TAKE | Codex high | — | test-author: fell and take conserve; flora nextest |
| UI-SHELL | Opus high (new UI) | §8 Q2 | headless shots on mock data; gdscript drag test |
| MARKS | renderer-worker (Opus high) | none to start; merges after the particle core | 0 px with no marks; frame time; stills |
| NOTICES | Codex high | — | test-author on hand-built watch rows |
| DOOR-ROUTE | Opus high | PATH-EXPORT, COLONIST-BODY, MAT-BUILT | test-author: door closed to Veilhound routes, open to colonists |
| J-GATHER | Opus high | CORE, FLORA-TAKE | test-author; labd quick: gather → store → eat, colony residual |
| J-DIG-BUILD | Opus high | CORE, MAT-BUILT | test-author: cells conserved; hitch per batch on wide |
| SESSION-COLONY | Codex high | CORE | session tests; README API rows |
| CENSUS-COLONY | Codex high | CORE (jobs as they land) | a 20-min labd quick with a scripted manager |
| J-WOOD-MEAT | Opus high | J-GATHER | test-author: strike = predator's hit rule; carcass conserves |
| J-CRAFT | Codex high | J-GATHER, J-DIG-BUILD | test-author: recipe conserves |
| UI-LIVE | Opus high (new UI) | UI-SHELL, SESSION-COLONY, MARKS, NOTICES | headless app play: stills and MP4 |
| SC5-BENCH | Opus medium | J-GATHER | labd: per-stage ms at 6, 24 and 100 colonists |
| COLONIST-LOOK | Codex medium | §8 Q4, COLONIST-BODY | specimen still beside the animals |
| EXIT-RUNS | Opus medium | J-WOOD-MEAT, CENSUS-COLONY, §8 Q1 | budget first; labd staged arms; read |

**Critical path:** COLONIST-BODY merge (Thu AM) → CORE (Thu) → J-GATHER (Fri AM) → J-WOOD-MEAT (Fri PM)
→ EXIT-RUNS (Sat) → fixes and Wrysk playing it (Sun). It is about 40 worker-hours, counting the test
passes and merges. The UI path runs beside it and joins on Saturday: UI-SHELL → SESSION-COLONY →
UI-LIVE.

**Questions for Wrysk, in blocking order:**
1. The colonist's food and mass scale.
2. The first job set and the UI flow.
3. What the shelter walls are made of, and their look.
4. The colonist's placeholder look (COLONIST-ROUGH).
5. A look review of each square map type (SC2), one type at a time.

## 1. What exists, and what P1 needs

| # | P1 item | On main now | P1 needs |
| --- | --- | --- | --- |
| 1 | **Colonists**, needs from gut, sleep and flight | **The slot:** `Colonist`, `Job`, `Carry`, `Needs` on the animal's entity (`colony/lib.rs:71-129`). `Needs` reads zero ("Nothing fills it yet", `:120-122`). **The placeholder:** `make_colonist` turns an *existing* founder body into a colonist (`:509-527`). **In flight:** COLONIST-BODY, a real colonist lineage, a god-tool spawn and a food budget | `Needs` filled from the body every boundary. Jobs yield to flight, sleep and an eating bout. The count, once §8 Q1 is answered |
| 2 | **Jobs**: fell, gather, hunt, dig, haul, build, craft, eat, sleep | **Two probe jobs**, `WalkTo` and `Take` (`colony/lib.rs:86-98`). **Plan, then one apply** (`:314-387`). **Straight-line steering** with no route (`:432-449`). **The boundary reads only `&World` and the bodies** (`:314`; the sim's call is at `sim/lib.rs:1120`). It cannot read the plants or the route graph, and it cannot write the world or the plants | A state machine per job kind, designations, nearest-first assignment and blocked reasons. **Route following:** `RouteGraph::distances` and `pursue` exist (`fauna/encounter.rs:1869`, `:1961`), but each lineage's graph is `pub(crate)` in `RouteCache` (`fauna/lib.rs:5436-5462`). A commit between ticks for writes to the world and the plants |
| 3 | **Claims** | Live reservations, released when a body departs (`colony/lib.rs:208-229`, `:819-823`). Targets are animal, plant, item and site (`:200-206`) | Claims on designations. A claim held past a work timeout is dropped with a blocked reason |
| 4 | **Items as real stocks** (4–6) | **The types:** `Item {Fruit, Wood, Stone, Meat, Meal}` (`colony/lib.rs:133-139`) and `Load {item, kg}` (`:115-118`). **Placing items:** `place_item`, a god tool that makes matter (`:548-563`). A carrier that leaves sets its load down (`:828-850`). **Plant takes:** `take_stand_fruit`, `take_dead_wood`, `take_carrion` (`flora/lib.rs:6662`, `:6607`, `:6644`); `book_export`, which re-books consumed as removed (`:7042`); `deposit` (`:6939`); `remove_stand` (`flora/edit.rs:198`) | **Loads carry stock:** organic, mineral and energy; cells for stone and spoil; m³ for water. A plant flow to the colony and back. **A colony ledger in the staged residual check** (`sim/staged.rs:66-117`). **Water has no free-water withdrawal:** only `AddWater` and `WithdrawPore` (`voxel/world.rs:65-115`) |
| 5 | **Store, workbench, shelter** | `Store`, `Building` and `BuildingKind {Store, Workbench, Shelter}` (`colony/lib.rs:162-196`), saved but unused | Blueprints, construction, store capacity, deposit and withdrawal, the workbench's recipe, and a shelter of the new wall material |
| 6 | **Shelter walls as a new voxel material** | **Materials:** `Material {Air, Bedrock, Rock, Soil}` (`voxel/material.rs:7-15`; props `:112`). **Batched edits:** `World::apply_batch` and the terrain change record (`voxel/world.rs:1915`, `:125`), whose readers update locally (TERRAIN-EDITS 6e450cd6). **No game path calls `apply_batch`**: only `crates/cubarium-voxel-sim/examples/terrain_edit_cost.rs:204,337`. The console's `m` sets one cell (`session/console.rs:481`) | `Wall` and `Door` materials with knobs: porosity, light, route effect. Plants never root on them. The renderer's palette. View codes (`session/lib.rs:105`). World `SCHEMA` 27 → 28 (`voxel/snapshot.rs:61`) |
| 7 | **Godot**: designations, blueprints, colonist bar, patch stock, blocked reasons | **Camera:** the free camera is a V toggle, and today's view stays the default (`game/world/world_view.gd:41-48`). **Input:** a click emits `cell_clicked` (`:657`), but `main.gd` never listens to it; left drag pans (`:663-672`). **Pick:** `free_pick` returns cell, face, material and animal (`crates/cubarium-godot/src/renderer.rs:348-362`). **UI:** the inspect panel, notices, the neon kit (`game/ui/neon/`). **Edit ops:** world edit ops in JSON (`session/session.rs:931`, applied at `:1522`), but Godot reaches them only through `command("edit …")`; there is no `edit` binding (`crates/cubarium-godot/src/lib.rs:307-375`). **Speed:** no speed buttons (the actions at `game/main.gd:141-163`), though `set_speed` is bound (`lib.rs:322`) | A colony mode with tools, drag boxes, previews, colony queries and the panels. A marks pass in the renderer: the render plan has none, and the snapshot passes `colony_events: &[]` (`gpu/snapshot.rs:664`) |
| 8 | **Notices from observatory counts** | The notices UI (`game/ui/notices.gd`), session notices, and whole-world populations over time (`crates/cubarium-observatory/src/observer.rs:178`, `history.rs:41-86`) | Counts per place, watched boxes, notice rules and their wording. Nothing names places today (`sim/habitat.rs` has no regions) |
| 9 | **1× and 3×** | `set_speed`. Wide world on 12 threads: 8.74× real time with no digs, 6.51× with an 8×8×2 dig every 3 s (`art/gen/runs/terrain-edits-2026-10-20/readout/tps-wide.txt`) | Buttons in the UI, and a measurement with colonists (SC5-BENCH) against roadmap §6 (3× ≤ 17 ms a tick) |
| 10 | **Colony state in the save** | Codec, validation, lift and re-entry (`colony/lib.rs:588-875`); `COLONY_SCHEMA` 1 (`:64`); installed on load (`sim/saved.rs:63`) | Designations, blueprints, work progress, pending edits and the ledger. `COLONY_SCHEMA` 2, so fresh worlds. Reloading mid-haul neither duplicates nor loses the load |
| 11 | **Headless play for labd** | The scripted harvester (`crates/cubarium/examples/support/harvest.rs`; hooked into `crates/cubarium/examples/voxel_census.rs:939`, `:1019`). Staged runs with a liveness check (`sim/staged.rs`) | A scripted colony manager (greedy, careful, no-shelter) and colony census columns |

**Measured, for the budgets.**
- **Dig hitch, wide world:** an 8×8×2 dig hitches 58–93 ms. The route graph adds 79–99 ms of it, and PATH-EXPORT targets ≤ 20 ms. The other per-dig readers: scent graph 3.3–4.3 ms (whole rebuild), flora sky drop up to 7.9 ms, root boxes 0.6–1.1 ms (`…/readout/cost-wide.txt`).
- **Animal cost:** about 0.09 ms per animal (roadmap SC5).
- **The colony boundary itself:** 0.03 ms a tick with 100 placeholder colonists (COLONY-BRIDGE, e1c53c73).

## 2. How P1 is put together

### 2.1 The tick: plan in the boundary, commit between ticks

1. **The boundary keeps its rule** (`colony/lib.rs:22-46`). Each colonist plans from the frozen view. One serial lane, in id order, writes the bodies' held actions, the claims and the carries.
   - New plan inputs: the plants' view, and the colonist lineage's route graph. Both come through a read-only accessor, `ExtView::route(founder) -> Arc<RouteGraph>`, taken from `RouteCache`.
2. **New output, `Out::Request(op)`.** It goes into a `ColonyRequests` resource and covers:
   - take fruit, dead wood or carrion;
   - fell;
   - dig and build cells;
   - deposit residue;
   - set a load down.
3. **The commit** runs at the end of `Sim::step` (`sim/lib.rs:758-781`), after the schedule, so it sits at the same point on every schedule mode. It drains the requests in `(colonist id, sequence)` order, with `&mut World`, `&mut Flora` and `&mut Fauna`.
   - Each result lands in the colony's state: a loose item, a carry, a building's progress.
   - The next tick's plan sees the result.
4. **Terrain requests wait in `PendingEdits`** and flush as one `World::apply_batch` once per `colony.edit_period_s` (1 s).
   - This is the roadmap §6 rule: an edit batch hitches at most ~100 ms, at most once a second.
   - `PendingEdits` is colony state, so it is saved.
5. **Determinism stays** as COLONY-BRIDGE has it.
   - Everything is sorted by id.
   - Nothing is keyed by `Entity`.
   - 1 vs 12 threads must agree.

### 2.2 Stocks and the audit

1. **`Load { item, stock }`** replaces `Load { item, kg }`:
   - fruit, wood, meat and meal carry the plants' `Taken` triple (`flora/lib.rs:4403`): organic, mineral and energy;
   - stone and spoil carry cells of their material;
   - water carries m³.
2. **The UI shows item units**, a log or a portion, through per-item knobs. The layers' organic-units-per-kg scales disagree by about 50× (`design/7_Research/harvest-budget-2026-10-19.md` §2): a whole large vaulttree is about 6 kg at the plants' 0.42 kg a unit.
3. **The plants' new flows:**
   - **`colony_*_out`:** a take the colony carries off, booked like `book_export` (`flora/lib.rs:7042`) but kept apart from exports;
   - **`colony_*_in`:** residue and waste the colony sets down (`deposit`).
4. **The animals' new flow:** `colony_in` books what a colonist swallows from the colony's stock.
5. **The colony ledger:** loose items + carries + stores + construction + pending + burned. It closes with the plants' and the animals' ledgers in `sim/staged.rs:66-117`. The liveness check reads it, as it reads the others.
6. **A harvest splits a stock once.** Felling, for example, splits the stand into three parts:
   - the wood, carried off as a load;
   - the foliage and fruit, set down as litter at the stump;
   - the stump, left as dead wood.

   The three sum to the stand.

### 2.3 Designations, claims, assignment, blocked reasons

1. **Designations.** `Designations` (sorted by id) holds:
   - **kinds:** `Fell(plant)`, `Gather(plants or faces)`, `Hunt(animal)`, `Dig(cells)`, `Build(blueprint)` and `Haul` (implicit, for every loose colony item);
   - **status:** open, claimed or done;
   - **`blocked: Option<Blocked>`**;
   - **a per-chunk index:** the engine lessons' points-of-interest index, used for job search (SC5).
2. **Assignment: nearest job first.** Each boundary, each idle colonist (in id order) takes the open designation nearest by route distance that is in its own route component and unclaimed. The roadmap's "faked" list keeps priorities and a work tab out of P1.
3. **The `Blocked` reasons:**
   - unreachable;
   - no colonist free;
   - claimed by another;
   - no store with room;
   - missing materials;
   - target gone;
   - out of reach (a dig cell with no standable face beside it);
   - every colonist asleep or fleeing.

   A designation that nobody takes for `colony.blocked_after_s` shows the most common reason. A colonist shows why its job stopped.

### 2.4 Moving

1. **Routes.** A colonist routes on its own lineage's graph, using a field cached per target, keyed by (goal node, graph version). The SC5 lever "shared route fields per job target" is built in from the start.
2. **Steering** is `RouteGraph::pursue` (`fauna/encounter.rs:1961`). The probes' straight `steer` (`colony/lib.rs:432`) stays for the last step.
3. **Wide-world fields are bounded.** The ring is 640 × 96 columns, so a field is at most about 61k nodes, which is fine for P1. On 512², long trips need S8's query layer (§4).

### 2.5 Needs, and yielding to the body

1. **`Needs`** is read from the body each boundary:
   - hunger from the reserve and the stomach;
   - rest from sleep debt;
   - fear from flight.
2. **A job yields to the body.** When the lineage's own rules have the body fleeing, asleep, drinking or mid-meal, the job holds no actions that tick.
3. **Eat and sleep are the body's own.** COLONIST-BODY's rules already make the colonist eat, drink and sleep. The colony adds only two preferences:
   - eat from a store when one holds food;
   - sleep in a shelter when one exists.

### 2.6 Buildings and materials

1. **The materials:**
   - **`Wall`** is solid, with its own porosity knobs. It is opaque to sky and light, routes like rock, and plants can't root on it.
   - **`Door`** is void to bodies and to water. It is closed in every lineage's route graph except the colonists'. A per-lineage validity bit does this, as the pathfinding plan's L0 already allows (§0).
2. **Blueprints** are data, as cell templates:
   - **store:** a footprint and a capacity;
   - **workbench:** a footprint;
   - **shelter:** walls, a door and a roof, with inner headroom ≥ 8 voxels for a 1 m colonist and a doorway at least as wide as its route disc.
3. **Buildings** are entities pinned to a cell (`Buildings`, `colony/lib.rs:184-196`). Their looks are interim, named as interim, until Wrysk picks.

### 2.7 Godot and the renderer

1. **Colony mode turns the free camera on.** Today's view stays the ambient default.
2. **Tools, drags and the panels** follow his answer to §8 Q2. The recommended flow is there.
3. **Godot reaches the colony through a new `edit(json) -> Variant` binding:**
   - `{"colony": {"op": "designate" | "cancel" | "blueprint" | "spawn" | "unlock", …}}` writes;
   - `query("colony")` and `query("patch", {box})` read.
4. **The renderer's marks pass** draws designations, blueprint ghosts, loose items, stores and workbenches.
   - What the sim holds arrives through the snapshot.
   - The drag preview is Godot's own (`free_set_preview`).

### 2.8 The save

- **`COLONY_SCHEMA` 2** holds designations, blueprints, job progress, pending edits and the colony ledger.
- **Validation is extended** in the same style as `colony/lib.rs:677-741`.
- **World `SCHEMA` 28** comes from the new materials. Both bumps mean fresh worlds.

### 2.9 Headless play

- **`voxel_census colony=SPEC.toml`** runs a scripted manager, beside `harvest=` (`voxel_census.rs:939`, `:1019`). It:
  - spawns N colonists at a minute;
  - places blueprints;
  - designates by rule each minute.
- **The three rules:**
  - **greedy:** every fruit stand and crowned vaulttree within R;
  - **careful:** a cap per hour, refuges left;
  - **no-shelter:** never builds the shelter.
- **Census columns:** colonists alive, deaths by cause, jobs done by kind, store stocks and the colony ledger.

## 3. Slices

**The rules for every slice:**
- **Setup.** Each slice gets its own worktree and branch off the latest main, with the target from `scripts/seed-target.sh <worktree>`. Commits name explicit paths. The parent merges.
- **Long work.** No tool call over 5 minutes (`timeout 270`). Longer work goes through labd (`scripts/lab/lab submit` or `lab quick`): the worker submits, hands back with job ids, and never waits or polls.
- **Tests.**
  - Each test filter runs once.
  - Every behaviour slice gets a `test-author` pass after it.
  - Tests never pin tuned defaults or world hashes.
- **Knobs and rules.**
  - Every number is a knob with a registry row, and `design/parameters.md` is regenerated.
  - No `unsafe`.
  - No windows: headless captures, or `scripts/hidden.sh`.
- **Looks.** Anything that changes the picture goes to Wrysk as PNG sheets with big labels in a header band, or as MP4s (x264 yuv444p crf 12, side by side).
- **Both checks before handing back:**
  - `cargo check --workspace --all-targets`;
  - `cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets`.
- **Godot extension.** Never rebuilt under his running app. Hand him the command instead.

**Lanes.**
- "Opus high" is `opus-high`, and "Opus, effort xhigh" is `opus-high` with the Agent `effort` parameter set to xhigh.
- `renderer-worker` is Opus high.
- Codex is `gpt-6.1-sol` through codex-lane, with Codex trailers only.

### Wave 0: in flight tonight (planned on, not planned here)

- **COLONIST-BODY**, the colonist lineage. It brings:
  - its knobs;
  - a god-tool spawn of a *new* body;
  - a whole-web budget;
  - a labd probe of 6 colonists × 4 seeds × 3 h.

  Its read feeds §8 Q1. **CORE branches after its code merges**, because both touch `colony/lib.rs` and `sim/lib.rs`. The probe's read can come later.
- **PATH-EXPORT.** Local route export. Wide ≤ 20 ms and 512² ≤ 40 ms per 8×8×2 dig is its target. DOOR-ROUTE waits for it (`fauna/encounter.rs`).
- **LIVE-512.** Its blocker list feeds §4.
- **SC2-STUDY.** It builds the three square map types as study options. Its sheets feed §8 Q5.
- **RENDER-FX-PLAN.** The particle slices. MARKS merges after their core.
- **The rest:** LAKE-SLEEP, WATER-SHADE-JOBS, FAUNA-GROW-2.

### Wave 1: Thursday, in parallel

| Slice | Lane | Files | Check |
| --- | --- | --- | --- |
| **CORE** | Opus, effort xhigh | **Colony crate:** `colony/lib.rs` split into `lib.rs` (install, dev ops, codec), `stock.rs` (stock-typed `Load`, `ColonyLedger`), `designate.rs` (designations, chunk index, `Blocked`), `jobs/mod.rs` (job table, dispatcher, nearest-first assignment, yield-to-body), `route.rs` (field cache, pursue), `needs.rs`, `requests.rs` (`ColonyRequests`, `PendingEdits`, commit), `buildings.rs` (records; dev op `place_building` for tests). The probes become jobs on the table. **Elsewhere:** `sim/lib.rs` (commit at the end of `step`); `sim/staged.rs:66-117` (colony residual); `fauna/ecs.rs` (`ExtView::route`) | **Tests** (test-author, after): plan and apply equal at 1 vs 12 threads; a request commits once; a save between ticks with pending edits reloads equal; a claim lost drops the job; the nearest reachable designation wins. **Labd quick:** 6 colonists on a wide world walk `WalkTo` routes across the seam and arrive; residuals within tolerance. **Also:** C1 suite on the touched crates |
| **MAT-BUILT** | Opus high | **Terrain:** `voxel/material.rs` (`Wall` = 4, `Door` = 5; `[world.materials.wall]`); `voxel/water.rs` (each material's water rule); `voxel/snapshot.rs:61` (SCHEMA 28). **Plants:** `flora/step.rs` (no rooting on `Wall`). **Renderer palette:** `gpu/palette.rs`, the bricks and mesh material tables, `crates/cubarium/src/voxel/present.rs`. **Names:** `session/lib.rs:105`; console `m` names (`session/console.rs:470-480`); `game/README.md` codes. **Never:** the generator never places either material | **Tests** (test-author): water conserved through set-material to and from each; plants never establish on a wall top; a door is void to water and bodies. **First checkpoint:** a sheet of three interim wall looks for §8 Q3, built in a headless free-camera test scene (`art/gen/runs/mat-built-2026-10-22/wall-looks.png`) |
| **FLORA-TAKE** | Codex high | `flora/lib.rs` (`colony_*_out` and `colony_*_in` ledger flows; `book_to_colony(Taken)`; `fell_stand(id) -> Felled { wood, litter, dead_wood }`, split by knob fractions; `return_from_colony(site, Deposit)`); `flora/edit.rs`; registry rows | **Tests** (test-author): a fell's three parts sum to the stand; every take and return keeps the books closed (pattern: `crates/cubarium-voxel-flora/tests/harvest_export.rs`). **Run:** `cargo nextest run -p cubarium-voxel-flora` once |
| **UI-SHELL** | Opus high (new UI) | **New:** `game/ui/colony/` (`colony_hud.tscn` and `.gd`: tool bar, colonist bar, patch panel, blocked chips; neon components as they are). **Edits:** `game/main.gd` (colony mode, `cell_clicked`), `game/world/world_view.gd` (a tool turns left drag into a box from two `free_pick`s; no tool, it pans as now; Esc or right click drops the tool). **Tests:** `game/tests/colony_fixtures/*.json` (mock `query("colony")` and `query("patch")`), `game/tests/colony_hud_shots.gd` | **Shots:** headless, `scripts/hidden.sh godot … --script res://tests/colony_hud_shots.gd`, on mock data. **Test:** a gdscript check that a drag yields the right designation JSON. **For Wrysk:** layout only; any look the kit lacks is named as interim |
| **MARKS** | renderer-worker | **Renderer:** new `crates/cubarium-gpu/src/wgpu_backend/render_core/marks.rs` and `shaders/rcore_marks.wgsl` (tinted cell tops and outlines, translucent ghost cells, small interim boxes for items and buildings; depth-tested against the mesh at MSAA 4×); one entry in `render_core.rs`'s pass order. **Plumbing:** `gpu/hosted.rs` and `crates/cubarium-godot/src/renderer.rs` (`free_set_preview`); `gpu/snapshot.rs` (the colony's marks copied from the pack) | **Kernels:** ≤ 160×90 first. **Parity:** with no marks, 0 px differ. **Cost:** frame time with 500 marks at normal and far zoom. **For Wrysk:** stills sheet, interim look. **Merge:** rebased after the particle core, to its `render_core.rs` pass list |
| **NOTICES** | Codex high | **New:** `session/watch.rs`, sampling the published snapshot each sim minute per watched box: lineage sightings and plant stocks by species, in a 3-h ring. **Edits:** `session/session.rs` (`query("patch", {box})`: stock now, change over 1 h, other eaters seen; notice rules → `Notice::say("colony", …)`). **Watched boxes:** Godot's patch selections and the store's surroundings; designation boxes from CORE's query once SESSION-COLONY lands | **Tests** (test-author) on hand-built rows: "absent for 2 h where it was seen most hours", "stock below a third of an hour ago", one notice per event, no repeat. **Wording:** interim |

### Wave 2: Friday

| Slice | Lane | Files | Check |
| --- | --- | --- | --- |
| **J-GATHER** | Opus high | **Jobs:** `colony/jobs/gather.rs` (fruit from designated stands and vine faces, and dead wood; work time per unit by knob; `Request::Take`), `colony/jobs/haul.rs` (loose colony items to the nearest store with room), `colony/jobs/eat.rs` (hungry, store has food: walk, take a portion, swallow), `colony/jobs/sleep.rs` (shelter if one exists). **Fauna:** `fauna/ecs.rs` (`ExtLane::swallow(id, Food, Taken)`, reusing `swallow`, `fauna/step/maintenance.rs:1041`; books `colony_in`) | **Tests** (test-author): the mass taken equals the mass carried equals the mass stored; a swallow from the store books on both sides; a fleeing colonist drops no load and holds no actions. **Labd quick:** 6 colonists, a dev-placed store, a gather designation; they gather, store and eat for 30 sim-min; colony residual |
| **J-DIG-BUILD** | Opus high | **Jobs:** `colony/jobs/dig.rs` (stand beside the cell within reach; work per cell by knob; `Request::Dig`; rock gives stone loads and soil gives spoil, both counted in cells; spoil hauled to a dump designation and set back as soil), `colony/jobs/build.rs` (haul materials to the site, build work per cell, `Request::Build`; the building's record on completion). **Data:** `colony/blueprints.rs` (store, workbench, shelter as cell templates, as data) | **Tests** (test-author): cells conserved (rock dug = stone held + stone built); a blueprint short of materials is blocked "missing materials"; an unreachable cell is blocked "unreachable". **Labd quick:** a colony digs a bank and builds a shelter on a wide world; hitch per flushed batch ≤ 100 ms, using `examples/terrain_edit_cost.rs`'s timers |
| **SESSION-COLONY** | Codex high | **Session:** `session/session.rs` (`{"colony": …}` edit ops into the colony's dev ops; queries `colony` and `colonist {id}`). **Godot:** `crates/cubarium-godot/src/lib.rs` (`edit(json) -> Variant` with its reply). **Docs:** `game/README.md` API rows. **Tests:** `session/tests.rs` | Session tests run once. No look change |
| **DOOR-ROUTE** | Opus high | `fauna/encounter.rs` (node and edge validity: a door cell closes a node for a lineage without `opens_doors`); `fauna/lib.rs` (`opens_doors` on the route rule, true only for the colonist lineage) | **Tests** (test-author): a Veilhound's graph has no path through a door, the colonist's does, and with no door cells the graph is unchanged. PATH-EXPORT's oracle stays equal |
| **CENSUS-COLONY** | Codex high | **New:** `crates/cubarium/examples/support/colony_manager.rs` (spec TOML: spawn, blueprints, rule per minute). **Edits:** `voxel_census.rs` (hook beside `harvest`; colony columns) | **Labd quick:** 20 sim-min, greedy rule, 6 colonists. Rows written, the liveness check passes |

### Wave 3: Friday evening to Saturday

| Slice | Lane | Files | Check |
| --- | --- | --- | --- |
| **J-WOOD-MEAT** | Opus high | **Jobs:** `colony/jobs/fell.rs` (work time per unit of wood; `Request::Fell` → wood loads at the stump), `colony/jobs/hunt.rs` (approach on the route; strike; butcher the carcass's carrion into meat loads, `flora/lib.rs:6644`). **Fauna:** `fauna/ecs.rs` (`ExtLane::strike(hunter, prey)`), `fauna/step/act.rs` (queued strikes resolved in id order with `predation::apply_hit` and the dodge rule, `fauna/predation.rs:313`, `:275`; a kill leaves a carcass through `act::kill`, `act.rs:1551`, with the cause "colonist") | **Tests** (test-author): a colonist's strike wounds by the same rule as a predator's; a carcass's carrion equals meat taken plus carrion left; a Veilhound hunting a colonist is unchanged. **Labd quick:** hunt one frondgrazer, butcher, store |
| **J-CRAFT** | Codex high | **Job:** `colony/jobs/craft.rs`: one recipe, a meal from fruit and meat, burning wood fuel at the workbench. The fuel leaves as `burned_out`, and its ash goes to litter at the bench through a deposit request. A cooking knob raises the gut's assimilation, never the matter. **Stock:** `colony/stock.rs` (the recipe's conversion) | **Tests** (test-author): the recipe conserves; a meal eaten goes into its parts' pools |
| **UI-LIVE** | Opus high (new UI) | **Godot:** `game/ui/colony/*` (tools → `session.edit`; colonist bar from `query("colony")`; patch panel from `query("patch")`; blocked reasons; 1× and 3× buttons through `set_speed`; dev menu: spawn colonists, grant unlocks); `game/main.gd`; `game/world/world_view.gd` (preview marks) | **Headless app session** under `scripts/hidden.sh` on a saved wide world: designate, colonists work. **For Wrysk:** stills plus a 3-min MP4 at 3×. **Extension:** he rebuilds it himself, or the worker does while his app is down |
| **SC5-BENCH** | Opus medium | **New:** `crates/cubarium-voxel-sim/examples/colony_cost.rs` (per-stage ms: boundary plan and apply, route fields, commit, the colonists' own senses and act) | **Labd:** 6, 24 and 100 colonists on the wide world at 2, 6 and 12 threads. Then name the lever if a colonist costs more than about 0.1 ms (§4) |
| **COLONIST-LOOK** (after §8 Q4) | Codex medium | **Model:** the chosen block-out promoted to the colonist lineage's model (the `colonist_models.py` script on `colonist-rough`, a0419aab), plus its coat in `crates/cubarium/src/voxel/colours.rs` | **Still:** `voxel_specimens --lineup` beside the animals. **For Wrysk:** the still |

### Wave 4: Saturday to Sunday

- **EXIT-RUNS** (Opus medium; needs §8 Q1's answer).
  1. **Budget first.** Write the whole-web budget and the predicted outcome per arm, from the harvest budget's numbers and the answer to Q1, before anything runs.
  2. **Then labd, staged** (segment 25, check_min 3, liveness):
     - wide world, seeds 1–4, from mature saved starts (about m360);
     - 6 colonists, unless Q1 says otherwise;
     - arms: control (no colony), greedy, careful, no-shelter;
     - 270 sim-min each, which is the roadmap's "90 minutes at 3×".
  3. **The read**, each arm against its control:
     - loftstriders and seedporters;
     - colonist deaths by cause;
     - the grove's stocks;
     - colony residual.
  4. **One arm saves and reloads mid-haul.** Carried and stored mass before the save must equal the mass after.
- **PLAY-CHECK** (the parent). Wrysk's one-liner to found a wide world in colony mode and play it. Stills and the MP4.
- **Astra review** at the P1 milestone. It is read-only, at the parent's call.

### Merge order and parallel files

1. **Thursday's merges.** MAT-BUILT, FLORA-TAKE, NOTICES and UI-SHELL touch separate crates and merge in any order. CORE merges once its test pass is in. MARKS merges after the particle core.
2. **Friday's pair.** J-GATHER and J-DIG-BUILD run side by side. They share only one line each in `colony/jobs/mod.rs`'s job table, and the second to merge resolves that line.
3. **The fauna file in sequence.** J-GATHER and J-WOOD-MEAT both touch `fauna/ecs.rs` (`ExtLane`), so they run one after the other.
4. **The route file.** DOOR-ROUTE touches `fauna/encounter.rs` only after PATH-EXPORT merges.
5. **The session file.** SESSION-COLONY and NOTICES both touch `session/session.rs`, in different match arms. NOTICES merges first.
6. **The Godot shell.** UI-LIVE builds on UI-SHELL's files, so they run in sequence.

## 4. The scale lane for P1, and P4 prerequisites that can start now

**P1 needs:**
- **SC1, the edit footprint.** P1's budget is an edit batch that hitches ≤ ~100 ms, at most once a second, on the wide world. That is met today (58–93 ms per 8×8×2 dig) and comfortably once PATH-EXPORT lands: its route-graph target is ≤ 20 ms, against 79–99 ms now. P1 needs nothing more from SC1.
  - **What's left is for 512²:** whole rebuilds of the scent graph (+15.5–22.6 ms per dig at 512²), root boxes (+5–10 ms), the litter graph (+3.7–11 ms) and plants' regather (23 ms at 512², per the colony ledger).
- **SC5, toward ~100 colonists.**
  - **Measure:** SC5-BENCH measures per-stage cost at 6, 24 and 100 colonists.
  - **Built in:** CORE builds two of the levers in from the start: a route field shared per job target, and a chunk index for job search.
  - **Next if needed:** colonists' senses read colony knowledge (designations, stores, claims) instead of scanning, and the animal pool gets more threads.
  - **Target:** 100 colonists plus the wild web inside the 1× and 3× budgets (roadmap §6).

**P4 prerequisites that can run beside P1** (each off P1's files):

| Package | Lane | Starts | Note |
| --- | --- | --- | --- |
| **SC2-GEN** | Opus high | after SC2-STUDY; tuning after §8 Q5 | **Three map types**, chosen per world (central massif, crater round a lake, tilted plateau), promoted from the study flag to a world option. Each is built and tuned at 256² first, then at 512². Several smaller springs feed a river and lake system (roadmap §8, water on big maps). The colony picks its site on whichever type the world has. If he later narrows the set, a type drops without reworking the others |
| **S8-QUERY** | Opus, effort xhigh | after PATH-EXPORT | L1/L2 queries for unbounded trips (pathfinding plan §0, S8). Colonists' long trips on 512² need it |
| **SC1-REST** | Opus high | Friday | Local scent graph, root boxes and litter graph on a dig (`fauna/scent.rs`, flora). Off P1's colony files. Merges before P4 |
| **FOUND-512** | Opus medium | after LIVE-512's read | Founding takes 207–248 s at 512² (`…/readout/cost-512.txt` header); profile it and cut the largest phase (placing 56 s, lake rest 52 s) |
| **CHUNK-PLAN** | Opus, effort xhigh (plan doc) | Saturday | Chunked terrain storage, coherent chunked saves and sparse free water (engine lesson 2), sized against LIVE-512's RSS and save peaks |

## 5. Schedule and critical path

**Thursday:**
- **Wrysk:** the morning questions (§8 Q1–Q3).
- **Merges:** COLONIST-BODY, PATH-EXPORT, LIVE-512.
- **Wave 1 starts:** CORE, MAT-BUILT, FLORA-TAKE, UI-SHELL, MARKS and NOTICES. That is six workers, plus test-author passes as each lands.

**Friday:** wave 2, five workers: J-GATHER, J-DIG-BUILD, SESSION-COLONY, DOOR-ROUTE and CENSUS-COLONY. SC1-REST and S8-QUERY start beside them if hands are free.

**Saturday:**
- **Wave 3:** J-WOOD-MEAT, J-CRAFT, UI-LIVE, SC5-BENCH and COLONIST-LOOK.
- **EXIT-RUNS:** the budget, then the submission, which is about 3 h of wall time on the desktop and eidolon together.

**Sunday:** the read of the exit runs, fixes, PLAY-CHECK, and Wrysk playing it.

**The critical path:** COLONIST-BODY → CORE (~8 h plus tests) → J-GATHER (~6 h) → J-WOOD-MEAT (~6 h) → EXIT-RUNS (~4–5 h with the runs) → fixes. That is about 40 worker-hours.

**What slips it:**
- CORE running long;
- an exit-run arm that fails its liveness check;
- Q1 answered after Saturday morning.

**Cutting, if time runs short**, in this order: J-CRAFT (meals), then the notice rules beyond the first two, then the no-shelter arm.

## 6. Decided: build it

1. **Colonists.** A real lineage with a jobs layer on the same entity (Q1). The first slice holds as many colonists as the wide strip carries (Q3), about 1 m and 8 voxels each (Q2).
2. **P1's content, as the roadmap's §5 lists it.**
   - **Jobs:** fell, gather, hunt, dig, haul, build, craft, eat and sleep.
   - **Claims.**
   - **Items:** 4–6, each a mass of a real stock (fruit, wood, meat, stone, a meal; water as a volume).
   - **Buildings:** a store, a workbench and a shelter of a new voxel material.
   - **Godot:** designations, blueprints, the colonist bar, patch stock and blocked reasons.
   - **Notices** from counts.
   - **Speeds:** 1× and 3×.
   - **The save** holds colony state.
3. **P1's fakes, as the roadmap lists them.**
   - No research: a dev menu grants unlocks.
   - Nearest job first, with no work tab.
   - No moods, no temperature, no new organisms.
4. **Digging and building.** Digs are single 0.125 m voxels, batched (Q6). Built walls and doors are terrain materials. Stores and workbenches are entities pinned to cells, with a chunk index (engine lessons 1–3).
5. **The camera.** The free camera, smooth and antialiased, with today's edge rules (Q9).
6. **The exit**, as the roadmap states it:
   - in 90 minutes at 3×, stripping the grove visibly costs loftstriders and seedporters;
   - a careful player keeps them;
   - ignoring the pack costs a colonist;
   - reloading mid-haul neither duplicates nor loses the load.

## 7. Engineering calls (mine), stated

1. **Colony writes commit between ticks**, at the end of `Sim::step`, and never inside the boundary. Terrain edits flush once per `colony.edit_period_s` (1 s).
2. **Items carry the sim's stock**, never kilograms. The UI shows item units through knobs.
3. **Dug soil becomes spoil.** It is hauled to a dump and set back as soil, so cells are conserved. The ground's mineral and seed bank on a dug face stay with the plants' own terrain booking (`flora/step.rs:6`).
4. **Hunting uses today's strike and wound rule** and today's carcass path. Meat is butchered carrion. There is no new combat.
5. **A meal is fruit and meat cooked with wood fuel.** The fuel leaves as a named output, and its ash goes to litter. Cooking raises how much the gut takes from the food (a knob), never the food's matter.
6. **A door is void to bodies and water, and closed to every route but the colonists'.** Wild animals steer by their route graphs, so they don't walk in.
7. **Colony mode turns the free camera on.** Today's view stays the ambient default.
8. **Assignment is nearest-first by route distance**, among reachable, unclaimed designations.
9. **Eat and sleep come from the colonist's body.** The colony adds only "from the store" and "in the shelter".
10. **Water as a carried volume is the last P1 item.** Colonists drink by their own rules. A `WithdrawFree` world command and water loads (WATER-CARRY, Codex high) follow only if Sunday has room.
11. **Interim looks for marks, items, the store and the workbench are named as interim**, and each goes to Wrysk as a still.

## 8. Questions for Wrysk, one at a time, in blocking order

Each goes to him alone, in plain words, with its pictures or numbers, and the work waits for his answer.
The order is what each blocks soonest:
- Q1 sets COLONIST-BODY's defaults at its Thursday merge, and EXIT-RUNS can't start without it.
- Q2 is needed before UI-SHELL starts on Thursday.
- Q3 sets MAT-BUILT's physics and palette and J-DIG-BUILD's costs on Friday.
- Q4 changes only the picture.
- Q5 blocks only the tuning of P4's SC2-GEN.

### Q1. How much does a colonist eat?

**What's going on.**
- **Mass sets appetite.** A colonist's appetite comes from its lineage's mass scale, as every animal's
  does. The harvest probe showed that this one number decides which stock a colony empties first.
  - **Fruit** crashes as soon as the colony takes about the world's fruit set: 9–10 units an hour, the
    rate fruit grows.
  - **Felling** crashes the sparse-crown grove at about 4 trees an hour over a session.
  - **Hunting** held at 4 grazers an hour, and dipped about 15 % at 10 (harvest budget §6).
- **The three scales.** The existing lineages disagree by about 50×, so three scales are on the table.
- **Fresh numbers coming.** COLONIST-BODY's probe tonight reports what 6 colonists actually ate at the
  scale it shipped. Quote those numbers when asking.

**Options, and what he'd see:**
- **A. The grazers' scale** (body ~290 units, eats ~65 an hour). One colonist eating half fruit takes
  about three times the world's fruit set.
  - **Fruit:** gathering it strips the fruit within the hour, and seedporters decline.
  - **Meat:** the colony lives mostly on hunting. By my estimate from the budget, grazers hold until
    about 20 colonists hunt them (≈ 0.2 adults an hour each, against a crash at 4–5 an hour).
  - **The match with his targets:** that line sits near his 1–2 dozen on the wide world. 512² has
    4.3× the floor, which puts the line near ~90 if the grazers scale with area, close to his ~100.
  - **The pack:** it turns on colonists as grazers thin.
- **B. A middle scale** (body ~80, eats ~9 an hour).
  - **Fruit:** it crashes at about 2 colonists eating half fruit.
  - **Meat:** it hardly matters.
  - **Felling:** for the shelter, it is the second crash.
- **C. The seedporters' scale** (body ~22, eats ~1.3 an hour). Fifteen colonists before fruit crashes.
  In P1, food never binds, and only felling bites.

**My recommendation: A.**
- **His food-budget call:** animals eat a real share of the plants, and A matches it.
- **His difficulty:** it lands at "Timberborn on hard".
- **His counts:** the hunting line falls near his 1–2 dozen and ~100.
- **The exit:** stripping fruit is a crash a player can see.

It is one knob, so moving it later is cheap.

**The question:** "Should a colonist eat like a grazer (A, food is the hard limit and the colony lives
by hunting), like a middle animal (B), or like a seedporter (C, food barely matters in P1)?"

### Q2. The first job set, and how orders are given

**What's going on.**
- **The job set.** P1 plans nine jobs: fell, gather (fruit and dead wood), hunt (strike, then butcher
  the carcass), dig, haul, build (store, workbench, shelter), craft (one recipe, a meal), and eat and
  sleep. Eat and sleep are the body's own, preferring the store and the shelter.
- **How orders work.** Orders are designations, and the nearest job is taken first. Colony mode
  turns the free camera on.
- **The cheapest cut.** Dropping craft saves about half a day: there would be no meals, and the
  workbench would only be built.

**Options, and what he'd see:**
- **A. A Timberborn-style tool bar.**
  - **The bar:** a row at the bottom: Fell, Gather, Hunt, Dig, Build ▸ (Store, Workbench, Shelter),
    Cancel.
  - **Giving orders:** with a tool picked, a left drag paints a box over the ground and a click picks
    one thing. Esc or right click drops the tool, and left drag pans again.
  - **The colonist bar:** chips along the top, each with the colonist's job, three dots for hunger,
    rest and fear, and a mark when it's blocked.
  - **The patch panel:** clicking ground with no tool opens it: stock, recent harvest, regrowth,
    other eaters.
- **B. Click first.** Click a thing to get a small menu (Fell this tree, Hunt this grazer, Dig here).
  There are no boxes, and building comes from a menu. There are fewer controls, but large areas take
  many clicks.
- **C. Both.** A for areas, B for single things.

**My recommendation: A, with all nine jobs.** It is the genre's habit and the fastest to read. The
meal gives the workbench a reason to exist. The layout is a proposal; the look stays his.

**The question:** "Tool bar with drag boxes (A), click menus (B), or both (C)? And keep all nine jobs,
or drop crafting for now?"

### Q3. What the shelter walls are built from, and how they look

**What's going on.**
- **A real material.** The shelter's walls are a new voxel material with real porosity, and they
  block light and routes.
- **The door.** It lets colonists through, and every other animal's routes treat it as closed.
- **The sheet.** MAT-BUILT draws three interim candidates headless on one test scene, in a sheet
  with labels:
  `/home/wrysk/wryskware/cubarium/.claude/worktrees/mat-built/art/gen/runs/mat-built-2026-10-22/wall-looks.png`.
  It exists after MAT-BUILT's first checkpoint, on Thursday.

**Options, and what he'd see:**
- **A. Timber from felled vaulttrees.** Warm plank courses.
  - **The cost:** the first shelter costs 3–4 large trees per colonist's share (harvest budget §2).
    On a sparse grove, building alone can crash it.
- **B. Dressed stone from dug rock.** Pale coursed blocks.
  - **The cost:** it takes digging labour and leaves a quarry scar. No trees.
- **C. Packed earth from the dig's own spoil.** Ochre layers.
  - **The cost:** digging into a bank for the room also makes its walls, so the dig and the walls
    come from one place.

**My recommendation: A.**
- **The hook:** it puts the grove at stake from the first build, the hook the probe confirmed for
  sparse groves.
- **The dig still matters:** it makes the room in the bank, and its stone goes to the workbench.

**The question:** "Which wall (timber A, stone B, earth C), and which of the three looks on the sheet?"

### Q4. The colonist's placeholder look

**What's going on.**
- **Interim cells for now.** COLONIST-BODY draws colonists with the interim animal cells.
- **The block-outs.** Three rough 1 m block-outs were made on 2026-10-19 and never merged:
  - the lineup: `/home/wrysk/wryskware/cubarium/.claude/worktrees/colonist-rough/art/gen/runs/colonist-2026-10-19/colonist-lineup.png`;
  - the close-up: `colonist-closeup.png`, in the same folder;
  - Blender files: `colonist-a.glb`, `colonist-b.glb` and `colonist-c.glb`, also there.

**Options, and what he'd see:**
- **A. Plain.** A slim settler; on the wide world, a thin dark post with a pale band.
- **B. Big head.** It reads as cute, and its face shows at 4 px a voxel.
- **C. Suit and pack.** A pale helmet and an orange pack.
  - **Reading:** the most distinct shape next to the animals.
  - **Later:** the pack can show a carried load.

**My recommendation: C**, as the P1 placeholder until an art pass. It is the easiest to tell apart
from the wildlife at a glance.

**The question:** "Which block-out should the colonists wear for now: A plain, B big head, or C suit
and pack (or none until an art pass)?"

### Q5. A look review of each square map type (SC2)

**What's going on.**
- **His leaning.** He said "my guess is that we'll want to keep all three generators". That is a
  leaning, not a final call, so the plan builds all three as map types, one per world: each asteroid
  is its own micro world.
- **The rule they replace.** The landform rule ("terrain never occludes terrain, peaks at the far
  edge") was written for a strip under a fixed camera.
- **What exists after tonight.** SC2-STUDY builds the three types at 256² behind a study flag, each
  founded and run for 20 sim-min.
- **The sheets.** Each type gets overviews from four sides, a low oblique and a top-down map, plus
  orbit MP4s if they come cheap. They go in
  `/home/wrysk/wryskware/cubarium/art/gen/runs/sc2-study-2026-10-21/`, with founding time, walkable
  share, water share and habitat areas for each.
- **The review is three short questions**, one type per message, in this order:
  1. the central massif (the Core's spring high in the middle, valleys running out to low rims,
     several smaller lakes);
  2. the crater (a ring of peaks round one central basin lake, springs on the inner walls);
  3. the tilted plateau (highlands along one side, falling to a lowland river and lake; today's rule
     widened to a square).

**Options for each type, and what he'd see:**
- **A. Keep it as built.** SC2-GEN tunes it at 256², then builds it at 512² unchanged in shape.
- **B. Keep it, with the changes he names.** For example, lower rims, a wider lake or gentler
  valleys. SC2-GEN makes them, and he sees a new sheet of that type before 512².
- **C. Set it aside for now.** It stays a study option, and the other types go ahead without it.

**My recommendation.** A or B for each, matching his leaning. Before each question, I check that type
against the things a colony needs, and bring him only what fails:
- the type's lake, groves, cliffs, caves and meadow all exist at a usable size;
- water settles and plants take within the 20 sim-min;
- from the free camera, no ridge hides most of the map from every side.

The massif goes first because its outward valleys give separate catchments, which P4's exit needs
("a crash stays local").

**The question, per type:** "Here is the [type] from four sides and from above. Keep it as it is
(A), keep it with changes (B, which?), or set it aside for now (C)?"

## 9. Risks

- **COLONIST-BODY slips.** CORE can't start, and the critical path moves a day.
  - **Mitigation:** CORE can begin on `make_colonist`'s placeholder colonists (an existing founder body,
    `colony/lib.rs:509`) and rebase the spawn later.
- **The boundary grows expensive.** Route fields per colonist on 640-column trips could cost more than
  the boundary's 0.03 ms.
  - **Mitigation:** fields are cached per target from the start, and SC5-BENCH measures it on Saturday.
- **Worker bugs look like scarcity** (roadmap §9): idle colonists, stale claims, endless retries.
  - **Mitigation:** blocked reasons are in CORE, and the exit read counts idle colonist-minutes per arm.
- **The audit drifts.** Three ledgers and a new one have to close together.
  - **Mitigation:** the colony residual joins the staged liveness check, so a drifting arm stops itself.
- **`render_core.rs` conflicts** between MARKS and the particle slices.
  - **Mitigation:** MARKS keeps to its own module and one entry in the pass list, and merges second.
- **The pack rebalances.** Colonists on the prey lists change the Veilhound's balance.
  - **Mitigation:** EXIT-RUNS reads Veilhound kills against control. A drift is a finding for him, not
    something to tune quietly.
- **Q1 comes late.** EXIT-RUNS starts with the shipped scale and reruns once he answers.
