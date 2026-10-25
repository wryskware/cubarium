---
design_status: exploration
last_reviewed: 2026-10-21
decision_refs: []
---

# Colony P1, the first playable slice: build plan for Thu 2026-10-22 → Sun 2026-10-25

P1-PLAN slices the roadmap's P1 (`design/colony-sim-roadmap-2026-10-19.md` §5 P1) into packages for
about four days of parallel work. It is a plan and a recommendation. It decides nothing that is
Wrysk's: §8 holds his six questions, one at a time, in blocking order.

**Revised the same day (P1-PLAN-REV)** against Astra's adversarial review
(`design/7_Research/astra-colony-p1-review-2026-10-21.md`, 22 findings, 10 marked defects). Each
finding was checked against the code; §10 gives its disposition and where the plan changed. The
largest changes: a Commit phase in every schedule (§2.1), a transaction rule for requests (§2.10),
stocks with one owner each (§2.2), doors solid to everything but colonists (§2.6), the dug face's
life kept (§2.11), and a small **CONTRACT** slice first that owns the shared files (§3.1).

Paths are shortened: `colony/` means `crates/cubarium-voxel-colony/src/`, `fauna/` means
`crates/cubarium-voxel-fauna/src/`, `flora/` means `crates/cubarium-voxel-flora/src/`, `voxel/` means
`crates/cubarium-voxel/src/`, `sim/` means `crates/cubarium-voxel-sim/src/`, `session/` means
`crates/cubarium-session/src/`, and `gpu/` means `crates/cubarium/src/sink/gpu/`. Line numbers are main
at `470155f3`; the colony, fauna, flora and sim crates are unchanged there since `aa3e741c`.

## Wrysk's calls this rests on

- **Q1 (2026-10-19).** Colonists are real animals in the sim plus a jobs system. The first slice aims
  at 1–2 dozen; the count should grow toward ~100 (scale lane SC5).
- **Q2.** Colonists are about 1 m and 8 voxels tall: humanoid settlers. The look is his.
- **Q3.** P1 runs on today's wide world (80 × 12 m), with as many colonists as the strip comfortably
  carries: "enough to get a sense".
- **Q4.** Readable local damage with costly recovery. A lost species stays lost.
- **Q6.** Dig and build in single 0.125 m voxels, batched.
- **Square worlds wrap both ways (2026-10-23).** Told that every world wraps only east–west today (north–south
  has hard edges) and that the bounded-edge plan (UNWRAP, §4) went the other way, he picked a torus for square
  worlds: "yeah wrap both ways, go with A". Earlier the same day: "we still do the ring world even zoomed out. thats
  fine, but we should make it so that 512sq worlds a wrapped at both sides." The strip stays a ring. Plan:
  design/wrap-both-ways-plan-2026-10-23.md.
- **Engine lessons 1–3.**
  - One terrain change record, with a dig order applied as one batch.
  - Built walls, floors and doors are new terrain materials, each declaring its water behaviour.
  - Workstations and stores are entities pinned to a cell, with a per-chunk index of points of interest.
  - The bevy ECS holds the colony layer.
- **Q9.** A Timberborn-style free camera, smooth and antialiased, with today's edge rules.
- **Colony food (2026-10-22).** Meat is the colony's staple for now: colonists keep their real body and upkeep, hunt,
  butcher and scavenge carcasses, and fruit is a side food. Farming comes later as the route to ~100 colonists. His
  words: "do option 1 for now, and farming will be a thing later, yeah". Evidence:
  `design/7_Research/colonist-food-2026-10-21/budget.md` (fruit feeds 0.6 colonist on the wide world; uneaten carrion
  16–30). The gather gate becomes unit-free whatever the food (budget §5).
- **Wall materials, Q3 (2026-10-22).** All three are valid; the player chooses, each with its own advantages and costs.
  His words: "i think all options are valid building materials. choosing what to build out of has different
  advantages and costs. stone is the most durable but takes much longer. wood is maybe the most comfortable, but also
  costs a lot of the world's ecology (a naive player might fell too many trees and then things go bad). neon door is
  fine i guess." Stone: most durable, slowest to build. Wood: most comfortable, costs the grove. Packed earth from the
  dig's spoil: the cheap and quick one, least durable (my reading, not his words, veto-able). Door: the neon panel.
  The sheet's three wall looks stay interim until the art pass.
- **Colonist placeholder look, Q4 (2026-10-22).** Block-out C (suit and pack) for now, interim only: "tbh i dont
  especially like any of them lol. C was okay i guess..". The real colonist look still needs a design pass.
- **Colonists arrive on a live world (2026-10-22, direction, not canon).** "i dont think colonists can come in on a
  fresh world with only founders. that doesnt quite fit them discovering a live world." His shape: terrarium mode grows
  a world; "once a world is advanced enough, you get the option to summon colonists"; also starter worlds, your own
  worlds, and "at any point you could take a saved checkpoint and start colony mode on it". The player is the
  colonists' AI, "there already kindof observing". The open problem he named: making simulation-accurate worlds
  without simming a fresh one for 24 h. Relayed to cubarium-50. Consequence here: colony quicks and tests found
  colonies on a matured checkpoint, not a just-founded world.
  **2026-10-24:** asked how the player reaches a grown world (a growing screen, starter worlds, or summon unlocking
  on any grown world), Wrysk: "C was the plan. when we get more settled, we might create some starter worlds." So
  summoning unlocks once a world passes a readiness check, on any grown or saved world; starter worlds come later.
  **2026-10-25:** told that a just-founded world passes the food check at minute 0 (its founders are full adult
  herds), and offered a minimum age, a share of the herds born in the world, or both, Wrysk: "i guess we do B. im
  not really sure tbh. we'll want to adjust." So summoning also waits until `landing.ready.born_share` (interim 0.5)
  of the world's huntable animals were born there rather than placed; the share is a knob to adjust.
- **Meat from hunting, not carrion (2026-10-24, direction).** "i dont love the idea of colonists just collecting
  carrion... like they shouldnt be eating rotting food... most meat that they eat should really be from hunting (or
  livestock later on)". This narrows the 10-22 food call above: colonists butcher their own kills, and scavenging
  carcasses they didn't kill stops being a meat source.
- **Colonists weigh the odds of a job, not a fixed danger (2026-10-25, direction).** Asked whether a
  Veilhound hunt should stay possible only at top priority with shy colonists refusing, Wrysk: "veilhound hunting
  will depend on whether colonists can build and have weapons they can equip. stronger weapons make them more
  confident (maybe generally, but i think i mean like they should have a sense of how likely they are to be able to
  do a job vs its safety, etc. a strong weapon tips those odds, so it doesnt ahve to make them more bold, it just
  changes the calculus they use to make the decision.) also like your suggestion, danger falls when multiple go. for
  the same mechanism as i just mentioned, not something hard coded like if hunting groups then ++decide." So a
  colonist estimates its chance of doing the job against its safety; a weapon it carries and the others going with
  it change that estimate (temperament still sets how much risk it accepts). No "predator quarry = danger 1" or
  group bonus written in as a rule. Until weapons and crafting exist, unarmed odds against a Veilhound stay bad.
- **Seeds on dug ground ride with the spoil, Q6 (2026-10-25).** Offered ride (they join the dump site's seed bank
  and may sprout there), rot (they become litter) or vanish (they leave the world, the old default), Wrysk: "i
  mean if its cheap they can ride along." It is cheap: the dug parcel already carries the seed banks, and a dump
  merges them into the site's bank once. `flora.spoil_seeds` defaults to ride.
- **Ore mining conserves mass too (2026-10-25, direction for later).** Told that digging and building conserve
  mass, Wrysk: "so when we do mining for ores and stuff, i want to preserve mass too. in order for those numbers to
  work, we can have ore deposits that are unnaturally rich compared to anything natural." So a mined ore cell
  yields only what its deposit holds, booked like any dug cell; richness is a knob, set beyond natural grades on
  purpose. Ores come later, with the tech tree (roadmap P3).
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
  one serial lane (`colony/lib.rs:314-387`). P1 puts **one serial assignment pass** in front of the plans.
- P1 adds a **Commit phase to every schedule**, after the barrier and before the clock and the
  observers. Every write the colony makes to the world, the plants, a body's gut or its own stocks lands
  there as a request with a receipt. Terrain edits wait in a capped queue and flush there once a period.
- **Every stock has exactly one owner**: a carry, a loose item, a store lot, a blueprint, a built cell
  or a pending request. Stocks are the sim's own: organic, mineral and energy by food class; cells;
  cubic metres. They never carry kilograms.
- **A small CONTRACT slice goes first.** It freezes the stocks, requests and receipts, save records,
  route epochs, the colony query and the mark DTOs, and it owns the shared files. Each job slice then
  writes only its own job module.
- **Two new voxel materials**: a wall and a door. Both are solid to everything by default. The colonist
  lineage alone passes a door, by one predicate that its routes and its motor share.
- **Godot** gets a colony mode on the free camera: tools, drag boxes, a colonist bar and a patch panel.
- **The renderer** gets a marks pass, fed by a marks DTO the sim publishes after each commit.

**Slices (details in §3):**

| Slice | Lane | Depends on | Check |
| --- | --- | --- | --- |
| CONTRACT | Opus, effort xhigh | COLONIST-BODY merged; PATH-EXPORT before its route step | test-author (§3.1); C1 on colony, sim, fauna; labd quick: a haul and a cell op through the flush |
| MAT-BUILT | Opus high | none (physics knobs after §8 Q3) | test-author: water, rooting, passage-class flips; look sheet for §8 Q3 |
| FLORA-TAKE | Codex high | none; merges after CONTRACT and fills its flora-flows stub | test-author: fell, take, excavate and return conserve; flora nextest |
| UI-SHELL (superseded: ORDERS-BRUSH + ORDERS-UI-SHELL, see §713 row) | Opus high (new UI) | §8 Q2; CONTRACT checkpoint 1 | headless shots; drag payload against CONTRACT's fixtures |
| MARKS | renderer-worker (Opus high) | CONTRACT checkpoint 1; merges after the particle core and CONTRACT | 0 px with no marks; frame time; stills |
| NOTICES | Codex high | none | test-author on hand-built watch rows |
| DOOR-ROUTE | Opus high | PATH-EXPORT, MAT-BUILT, COLONIST-BODY | test-author: routes and motion through a door, on warm caches |
| J-GATHER | Opus high | CONTRACT, FLORA-TAKE | test-author; labd quick: gather → haul → store → eat |
| J-DIG-BUILD | Opus high | CONTRACT, FLORA-TAKE, MAT-BUILT; defaults from §8 Q3 and Q6 | test-author: cells and dug parcels conserved; flush hitch on wide |
| J-WOOD-MEAT | Opus high | CONTRACT, FLORA-TAKE | test-author: strikes run the predator's machine; butchering takes from the pool |
| SESSION-COLONY | Codex high | CONTRACT | session tests on CONTRACT's fixtures; README API rows |
| CENSUS-COLONY | Codex high | CONTRACT (jobs as they land) | a 20-min labd quick with a scripted manager |
| FOUND-STARTS | labd (the parent) | the last schema-affecting merge | four mature starts at about m360 |
| LOOP-CHECK | Opus medium | J-GATHER, J-DIG-BUILD, DOOR-ROUTE, CENSUS-COLONY | labd: designate → gather → haul → build a shelter → eat → sleep; a Veilhound kept out |
| UI-LIVE | Opus high (new UI) | UI-SHELL, SESSION-COLONY, MARKS, NOTICES, J-GATHER, J-DIG-BUILD | headless app play on the real loop: stills and MP4 |
| SC5-BENCH | Opus medium | J-GATHER | labd: per-stage ms at 6, 24 and 100 colonists, plus 100 idle claimants and a route-breaking edit |
| COLONIST-LOOK | Codex medium | §8 Q4, COLONIST-BODY | specimen still beside the animals |
| EXIT-RUNS | Opus medium | LOOP-CHECK, J-WOOD-MEAT, FOUND-STARTS, §8 Q1 | budget first; labd staged arms; read |
| J-CRAFT | Opus high | §8 Q2 keeps craft; only after EXIT-RUNS is submitted | test-author: recipe conserves; cooked lots digest as cooked |

**Critical path:** COLONIST-BODY merge (Thu AM) → CONTRACT (Thu) → J-DIG-BUILD (Fri, with J-GATHER
and J-WOOD-MEAT beside it) → LOOP-CHECK (Sat AM) → EXIT-RUNS (Sat) → fixes and Wrysk playing it
(Sun). About 30 worker-hours lie on the path, counting test passes and merges. FOUND-STARTS runs on
labd overnight, beside the jobs. The UI path runs beside it and joins on Saturday: UI-SHELL →
SESSION-COLONY → UI-LIVE.

**Questions for Wrysk, in blocking order:**
1. The colonist's food and mass scale.
2. The first job set and the UI flow.
3. What the shelter walls are made of, and the wall's and the door's look.
4. (Q6) What happens to the seeds on ground the colonists dig.
5. (Q4) The colonist's placeholder look (COLONIST-ROUGH).
6. (Q5) A look review of each square map type (SC2), one type at a time.

## 1. What exists, and what P1 needs

| # | P1 item | On main now | P1 needs |
| --- | --- | --- | --- |
| 1 | **Colonists**, needs from gut, sleep and flight | **The slot:** `Colonist`, `Job`, `Carry`, `Needs` on the animal's entity (`colony/lib.rs:71-129`). `Needs` reads zero ("Nothing fills it yet", `:120-122`). **The placeholder:** `make_colonist` turns an *existing* founder body into a colonist (`:509-527`). **In flight:** COLONIST-BODY, a real colonist lineage, a god-tool spawn and a food budget (it takes fauna `SCHEMA` 96 → 97) | `Needs` filled from the body every boundary. A handshake between job and body (§2.5). The count, once §8 Q1 is answered |
| 2 | **Jobs**: fell, gather, hunt, dig, haul, build, craft, eat, sleep | **Two probe jobs**, `WalkTo` and `Take` (`colony/lib.rs:86-98`). **Plan, then one apply** (`:314-387`); a colonist whose claim loses drops its job (`:363-369`). **Straight-line steering** with no route (`:432-449`). **The boundary reads only `&World` and the bodies** (`:314`; the sim's call is at `sim/lib.rs:1108-1122`). It can't read the plants or a route graph, and it can't write the world or the plants | A state machine per job kind, designations, a serial assignment pass, and blocked reasons. **Route following:** `RouteGraph::distances` and `pursue` exist (`fauna/encounter.rs:1869`, `:1961`), but each lineage's graph is `pub(crate)` and built lazily by `routes` (`fauna/lib.rs:5819`); `ExtView` holds only the bodies (`fauna/ecs.rs:651-692`). A Commit phase for writes to the world, the plants and the guts |
| 3 | **Claims** | Live reservations, released when a body departs (`colony/lib.rs:208-229`, `:819-823`). Targets are animal, plant, item and site (`:200-206`); a plant or site claim is always granted (`:453-458`) | Reservations with quantities and store room, made in the assignment pass. A claim held past a work timeout is dropped with a blocked reason. Claims bind colonists only, never wildlife |
| 4 | **Items as real stocks** (4–6) | **The types:** `Item {Fruit, Wood, Stone, Meat, Meal}` (`colony/lib.rs:133-139`) and `Load {item, kg}` (`:115-118`). **Placing items:** `place_item`, a god tool that makes matter (`:548-563`). A carrier that leaves sets its load down (`:828-850`). **Plant takes:** `take_stand_fruit`, `take_dead_wood`, `take_carrion` (`flora/lib.rs:6662`, `:6607`, `:6644`), each by site and pro rata; `book_export`, which re-books consumed as removed (`:7042`); `deposit`, which seeds `initial_mineral` on a new face (`:6939`), and `deposit_recycled`, which doesn't (`:6946`); `remove_stand` (`flora/edit.rs:198`) | **Stocks with one owner each** (§2.2). A plant flow to the colony and back. **A colony ledger and cross-layer equalities** in the staged residual check (`sim/staged.rs:66-117`, which checks each layer only against itself). **Water has no free-water withdrawal:** only `AddWater` and `WithdrawPore` (`voxel/world.rs:65-115`) |
| 5 | **Store, workbench, shelter** | `Store` (held as `BTreeMap<Item, f64>`), `Building` (kind and origin only) and `BuildingKind {Store, Workbench, Shelter}` (`colony/lib.rs:162-196`), saved but unused | Blueprints, construction with supplied and embodied stock, store capacity with reserved room, deposit and withdrawal, and a shelter of the new wall material with a door |
| 6 | **Shelter walls as a new voxel material** | **Materials:** `Material {Air, Bedrock, Rock, Soil}` (`voxel/material.rs:7-15`; props `:112`). **Batched edits:** `World::apply_batch` and the terrain change record (`voxel/world.rs:1915`, `:125`), whose readers update locally (TERRAIN-EDITS 6e450cd6). `apply_batch` returns aggregate counts and skips out-of-range cells (`:1915-1960`). The solid version moves only on solidity flips (`voxel/edit_log.rs:73-75`, `:236-245`). **No game path calls `apply_batch`**: only `crates/cubarium-voxel-sim/examples/terrain_edit_cost.rs:204,337`. The console's `m` sets one cell (`session/console.rs:481`) | `Wall` and `Door` materials with knobs. Plants never root on them. A passage class, so a door change moves the solid version. The renderer's palette. View codes (`session/lib.rs:105`). World `SCHEMA` 27 → 28 (`voxel/snapshot.rs:61`) |
| 7 | **Godot**: designations, blueprints, colonist bar, patch stock, blocked reasons | **Camera:** the free camera is a V toggle, and today's view stays the default (`game/world/world_view.gd:41-48`). **Input:** a click emits both `animal_clicked` and `cell_clicked` (`:647-659`), but `main.gd` never listens to the second; left drag pans (`:660-672`). **Pick:** `free_pick` returns cell, face, material and animal (`crates/cubarium-godot/src/renderer.rs:348-362`). **UI:** the inspect panel, notices, the neon kit (`game/ui/neon/`). **Edit ops:** world edit ops in JSON (`session/session.rs:931`, applied at `:1522`), but Godot reaches them only through `command("edit …")`; there is no `edit` binding (`crates/cubarium-godot/src/lib.rs:307-375`). **Speed:** no speed buttons (the actions at `game/main.gd:141-163`), though `set_speed` is bound (`lib.rs:322`) | A colony mode with tools, a frozen drag payload, previews, colony queries and the panels. A marks pass in the renderer, fed by a colony marks DTO through the live hook (`gpu/hosted.rs:2187-2198`, `gpu/snapshot.rs:317`). The snapshot's `colony_events: &[]` (`gpu/snapshot.rs:664`) is the wild colonies' event stream, not this |
| 8 | **Notices from observatory counts** | The notices UI (`game/ui/notices.gd`), session notices, and whole-world populations over time (`crates/cubarium-observatory/src/observer.rs:178`, `history.rs:41-86`) | Counts per place, watched boxes, notice rules and their wording. Nothing names places today (`sim/habitat.rs` has no regions) |
| 9 | **1× and 3×** | `set_speed`. Wide world on 12 threads: 8.74× real time with no digs, 6.51× with an 8×8×2 dig every 3 s (`art/gen/runs/terrain-edits-2026-10-20/readout/tps-wide.txt`) | Buttons in the UI, and a measurement with colonists (SC5-BENCH) against roadmap §6 (3× ≤ 17 ms a tick) |
| 10 | **Colony state in the save** | Codec, validation, lift and re-entry (`colony/lib.rs:588-875`); `COLONY_SCHEMA` 1 (`:64`); installed on load (`sim/saved.rs:63`). A colonist record whose body no longer stands is dropped with its carry (`:784-814`). Flora (`flora/snapshot.rs:85`, `SCHEMA` 44) and fauna (`fauna/snapshot.rs:240`, `SCHEMA` 96) save positionally, so new ledger lines are bumps | Every stock owner, job phase, pending request, receipt, reservation and the flush clock. **Four bumps with named owners** (§2.8), so fresh worlds. Reloading mid-haul continues exactly; no carry is ever dropped |
| 11 | **Headless play for labd** | The scripted harvester (`crates/cubarium/examples/support/harvest.rs`; hooked into `crates/cubarium/examples/voxel_census.rs:939`, `:1019`). Staged runs with a liveness check (`sim/staged.rs`) | A scripted colony manager (greedy, careful, no-shelter) with grants booked as external inputs, and colony census columns |

**Measured, for the budgets.**
- **Dig hitch, wide world** (`…/readout/cost-wide.txt`, AFTER, 6 reps). Two different measures, which the
  first draft mixed:
  - **The worst tick** (`hitch ms`): its excess over control is 58–93 ms on average across the four
    shapes, and 90–122 ms at the max. An 8×8×2 dig is 93 ms on average and 122 ms at the max, so today
    the max breaks the ~100 ms budget.
  - **The 40-tick window** (`readers`, summed over one plant step): the route graph adds 79–99 ms of a
    86–119 ms window excess. How much of it falls in the worst tick the table can't say.
  - PATH-EXPORT targets the route graph at ≤ 20 ms. The other per-dig readers in the window: scent graph
    3.3–4.3 ms (whole rebuild), flora sky drop up to 7.9 ms, root boxes 0.6–1.1 ms.
- **Animal cost:** about 0.09 ms per animal (roadmap SC5).
- **The colony boundary itself:** 0.03 ms a tick with 100 placeholder colonists (COLONY-BRIDGE, e1c53c73).

## 2. How P1 is put together

### 2.1 The tick: assign, plan, apply; commit after the barrier

1. **The boundary keeps its rule** (`colony/lib.rs:22-46`). Each colonist plans from the frozen view,
   and one serial lane, in id order, writes the bodies' held actions, the claims and the carries. It
   gains three steps, in this order:
   - **route preparation:** the colonist lineage's graph is prepared once, against the world the
     animals read this tick (the live world, or the overlapped tick's read copy), and handed to the
     plans as an immutable epoch (§2.4);
   - **one serial assignment pass** (§2.3);
   - **the plans**, which now also read the plants' view as the boundary finds it. That is after the
     plant step on the chained tick (`sim/lib.rs:541-543`), and mid-step on the overlapped one
     (`:1192-1199`, `:1325-1338`).
2. **A new output, `Out::Request(op)`**, goes into `ColonyRequests`. It carries every write the colony
   makes beyond its claims and the bodies' held actions; §3.1 lists the variants.
3. **The Commit phase**, `TickPhase::Commit`, sits after `Settle` and before `Advance` and `Sample` in
   all four schedules: the chained tick, the overlapped tick (in both of its chains), the static arena
   and frozen water (`sim/lib.rs:511`, `:557-575`, `:611`, `:620`). So:
   - wildlife has eaten, the planned drink has been withdrawn, and the barrier has spawned and
     despawned bodies before any colony write;
   - the observers in `Sample` (`add_samplers`, `add_static_samplers`, `:848-882`) see committed state;
   - `step_static` runs `StaticTick` directly (`:788-791`), and that schedule has the phase too, so
     both entry points drain the requests.

   Commit drains the requests in `(colonist id, sequence)` order with `&mut World`, `&mut Flora` and
   `&mut Fauna`, under the transaction rule (§2.10). The next tick's boundary sees the receipts.
4. **Terrain requests queue in `PendingEdits`.** They flush at Commit on ticks where
   `tick % edit_period_ticks == 0` (from `colony.edit_period_s`, 1 s), in op-id order, with at most
   `colony.flush_max_cells` cells and `colony.flush_max_chunks` dirty chunks per flush.
   - The rest wait. The backlog shows in the colony query, and a waiting designation shows "waiting
     to commit".
   - The flush clock counts sim ticks, never wall time, and it is saved.
   - This is the roadmap §6 rule: an edit batch hitches at most ~100 ms, at most once a second. The
     caps make it a bound, not a hope.
5. **Determinism, scoped** (Astra 2):
   - **The order:** colonists by id, requests by `(colonist, sequence)`, designations and ops by id,
     and cells canonical, with x wrapped. Nothing is keyed by `Entity`, worker completion or wall time.
   - **Exact equality, 1 vs 12 threads,** on the static and frozen-water schedules: colony save bytes
     and fauna snapshot bytes.
   - **The live schedules** (chained and overlapped) are tested for ordering, conservation and bounded
     water differences, not bytes, because the water's folds reassociate across thread counts
     (`design/fauna-ecs-plan-2026-10-19.md:297-300`).
   - **No equality across schedules:** the chained and overlapped ticks show the colony the plants at
     different points.

### 2.2 Stocks, owners and the audit

1. **A stock** (`colony/stock.rs`) is one of:
   - **`Bio { food, parcel }`:** the plants' `Taken` triple (`flora/lib.rs:4403`), organic, mineral
     and energy, tagged with the animals' food class (fruit, carrion as meat, dead wood as wood). A
     body's gut then puts it in the right pool; digestion runs per class
     (`fauna/step/maintenance.rs:1135-1166`).
   - **`Meal { parts, cooked }`:** a list of class lots, with a cooked flag. Only J-CRAFT makes one
     (§7.7).
   - **`Cells { material, count, parcel }`:** stone and spoil, counted in cells. Spoil carries what the
     dug face held (§2.11).
   - **`Water { m3 }`:** the last P1 item (§7.17).

   Split and merge are exact for each component.
2. **One owner each:** a carry, a loose item, a store lot, a blueprint's supplied stock, a built cell's
   embodied stock, or a pending request. Moving a stock changes its owner in one write, and nothing
   copies one. The codec refuses a save in which a stock has two owners or none.
3. **Stores** hold lots by item. Capacity is in item units, with room reserved for inbound hauls
   (§2.3). **Buildings** keep the supplied stock of an unfinished blueprint and the embodied stock of
   each built cell (§2.6).
4. **The UI shows item units**, a log or a portion, through per-item knobs. The layers'
   organic-units-per-kg scales disagree by about 50× (`design/7_Research/harvest-budget-2026-10-19.md`
   §2): a whole large vaulttree is about 6 kg at the plants' 0.42 kg a unit.
5. **The plants' new flows** (FLORA-TAKE):
   - **`colony_*_out`:** what the colony takes off, moved from `consumed_*_out` the way `book_export`
     does it (`flora/lib.rs:7042`), but kept apart from exports;
   - **`colony_*_in`:** what the colony sets back. It goes through `deposit_recycled` (`:6946`), never
     `deposit` (`:6939`), which seeds `initial_mineral` on a new face. A refused return leaves the stock
     with its owner.
6. **The animals' new flow** (CONTRACT): `swallowed_colony`, the part of `swallowed` that came from
   colony stock. `swallow`'s own booking (`fauna/step/maintenance.rs:1041-1059`) stays as it is, so
   nothing is counted twice.
7. **The colony ledger** has these lines:
   - `granted_in`: dev grants, an explicit external source;
   - `from_flora` and `to_flora`;
   - `eaten_out`;
   - `burned_out`: an explicit sink, for fuel;
   - cells by material, and water in m³.

   Held stock is carries + loose items + stores + supplied + embodied + pending.
8. **The audit** joins `sim/staged.rs:66-117`, which today checks each layer only against its own
   ledger:
   - the colony's own residual, for each component;
   - **three cross-layer equalities**, each for organic, mineral and energy:
     - flora `colony_out` = colony `from_flora`;
     - colony `to_flora` = flora `colony_in`;
     - colony `eaten_out` = fauna `swallowed_colony`;
   - **cells:** each material's change in world cells from colony ops equals the colony's cell flows;
   - **water** in m³, against the world ledger.

   No sum mixes units. The liveness check reads all of them.
9. **A harvest splits a stock once.** Felling, for example, splits the stand into three parts, which
   sum to the stand:
   - the wood, carried off as a load;
   - the foliage and fruit, set down as litter at the stump;
   - the stump, left as dead wood.

### 2.3 Designations, assignment, claims and arbitration

1. **Designations.** `Designations` (sorted by id) holds:
   - **kinds:** `Fell(stand)`, `Gather(stands or faces)`, `Hunt(animal)`, `Butcher(site)`,
     `Dig(cells)`, `Dump(cells)`, `Build(blueprint)` and `Haul` (implicit, for every loose colony item);
   - **status:** open, claimed or done;
   - **`blocked: Option<Blocked>`**;
   - **a per-chunk index:** the engine lessons' points-of-interest index, used for the job search (SC5).
2. **Assignment is its own serial pass** at the start of the boundary, before any plan (Astra 14).
   - Idle colonists go in id order. Each takes the nearest open designation by route distance that it
     can reach. One bounded search outward from the colonist finds it (`colony.work_search_steps`,
     over the chunk index), never one field per candidate (§2.4).
   - The pass keeps a scratch reservation table: targets, quantities (the fruit left after earlier
     picks in this pass) and store room.
   - Ties go to the lower designation id.
   - The result is frozen, and the per-body plans read it.
   - The roadmap's "faked" list keeps priorities and a work tab out of P1.
3. **Claims bind colonists only.** They are colony reservations, not wildlife reservations.
4. **Wildlife eats first** (Astra 4). The animals' act eats inside the tick (`sim/lib.rs:1143-1144`,
   `:1337-1338`). The colony's takes land at Commit afterwards, in colonist id order. At Commit a take
   checks that:
   - the colonist still stands and still holds the job generation and the claim;
   - it is within reach of the target;
   - the designated stand id still occupies the site.

   It books only what the take returned. The plants' takes go by site and pro rata, and may be partial
   or empty (`flora/lib.rs:6644-6686`). A partial or empty take is a receipt like any other, and the
   job decides what to do next.
5. **Hunt, then butcher.** `Hunt(animal)` ends at the kill. Its carcass becomes `Butcher(site)`: a
   claim on taking from that site's carrion pool, never ownership of the carcass (a kill pools its
   carrion at the body's site, `fauna/step/act.rs:1599-1609`). Scavengers may eat from it meanwhile.
6. **The `Blocked` reasons:**
   - unreachable;
   - route not ready (no prepared graph yet, which is not unreachable);
   - no colonist free;
   - claimed by another;
   - no store with room;
   - missing materials;
   - target gone;
   - out of reach (no approach face within reach);
   - waiting to commit (the flush backlog);
   - occupied (an animal stands in the cell);
   - flooded (standing water in a cell being filled);
   - every colonist asleep or fleeing.

   A designation that nobody takes for `colony.blocked_after_s` shows the most common reason. A
   colonist shows why its job stopped.

### 2.4 Moving

1. **Route preparation** (Astra 13). The boundary prepares the colonist lineage's graph once a tick,
   through the crate's own `routes` (`fauna/lib.rs:5819-5837`), against the world the animals read. It
   hands the plans an immutable `RouteEpoch`, keyed by (world id, solid version). A missing graph is
   `Blocked(RouteNotReady)`, never "unreachable".
2. **Work sites, not cells.** A dig or build cell is often solid and is never a route node. Each target
   resolves to approach faces with height, clearance and reach checks, cached per epoch. They are
   cached as `Site`s, never as node indices, which change across rebuilds.
3. **Fields only for active destinations.** A field is keyed by (goal face, epoch) and the cache is
   capped at `colony.route_fields_max`, evicting the least recently used, with ties by goal. The
   SC5 lever "shared route fields per job target" is built in from the start.
4. **Steering** is `RouteGraph::pursue` (`fauna/encounter.rs:1961`). The probes' straight `steer`
   (`colony/lib.rs:432`) stays for the last step. `pursue` returning `None` counts as arrival only
   within reach; otherwise the colonist replans.
5. **The bound is measured, not assumed** (Astra 19).
   - Nodes are support faces at every height (`fauna/encounter.rs:63-85`), so caves and shelter roofs
     add nodes beyond the ring's 640 × 96 = 61k columns.
   - Each field is a hash map over every node it reached (`:1869-1893`).
   - CONTRACT prints node, edge and field-byte counts for the colonist graph on the wide world.
     SC5-BENCH measures 100 idle claimants, dispersed jobs, and an edit that invalidates warm routes.
   - On 512², long trips need S8's query layer (§4).

### 2.5 Needs, and the handshake between job and body

1. **`Needs`** is read from the body each boundary:
   - hunger from the reserve and the stomach;
   - rest from sleep debt;
   - fear from flight.
2. **Each job phase has one driver** (Astra 15).
   - **Job-driven phases:** travel, work, `SeekingFood` and `TravelToRest`. The job holds the body's
     actions (`ExtLane::hold`, which replaces the controller's choice, `fauna/ecs.rs:720-729`), with
     `feed` at 0.
   - **Body-driven phases:** eating, sleeping, fleeing and drinking. The job holds nothing.
   - **Fleeing preempts any phase.** The job keeps its carry. It keeps its reservations for
     `colony.yield_hold_s`, then releases them, and it resumes from its saved phase.
3. **Eating from a store** is a work phase at the store. The transfer is a `Feed` request at Commit.
   - It is bounded by the stomach's room, computed from the body at that moment, the way `gut_bite`
     bounds a bite (`fauna/step/maintenance.rs:1088-1101`). `swallow` alone has no bound (`:1041`).
   - The receipt says how much went in, and the rest stays in the store.
   - While it eats at the store the job holds `feed` at 0, so the colonist doesn't also bite wild food
     that tick: one budget.
4. **Sleeping in a shelter.** The job walks the colonist to the shelter (`TravelToRest`) and hands
   over there. The body's own sleep rule takes it from there.
5. **Eat and sleep stay the body's own.** COLONIST-BODY's rules already make the colonist eat, drink
   and sleep. The colony adds only the two preferences: eat from a store when one holds food, and sleep
   in a shelter when one exists.

### 2.6 Buildings and materials

1. **The materials** (MAT-BUILT):
   - **`Wall`** is solid, with its own porosity knobs. It is opaque to sky and light, routes like rock,
     and plants can't root on it.
   - **`Door`** is **solid by default**: to water, light, scent, every body's motor and every
     lineage's routes. The colonist lineage alone passes it, by one passage predicate that its route
     graph (its L0 bits and standable faces) and its motor's solid test (`fauna/body.rs:4184`) share.
     DOOR-ROUTE builds that predicate. Plants can't root on a door.
   - **Why solid by default** (Astra 5 and 6):
     - A wild body's motion checks solid overlap and water, not route permission
       (`fauna/step/act.rs:484-515`; `fauna/body.rs:3854-3935`). A door void to bodies would let a
       held step, a flight or a lunge through it.
     - Route caches and L0 patching key only on the solid version (`fauna/lib.rs:5798-5837`;
       `fauna/route_l0.rs:763-773`), which moves only on solidity flips. An Air→Door edit on a void
       door would leave every warm wild route open.
     - A solid door is shut to everything that exists today, without changing any of it.
   - **Passage-class flips.** The edit log counts an edit as a flip when its passage class (void,
     solid or door) changes (`voxel/edit_log.rs:73-75`, `:236-245`). Air↔Door and Door↔Wall/Rock/Soil
     then all advance the solid version, and every warm route graph patches.
2. **Occupancy.** A cell turning solid (a wall, a door or a dump) with an animal's disc and height in it
   waits (`Occupied`) for `colony.occupied_retry_s`, then is refused. A colonist standing in a door
   cell doesn't block the door.
3. **Blueprints** are data, as cell templates:
   - **store:** a footprint and a capacity;
   - **workbench:** a footprint;
   - **shelter:** walls, a door and a roof, with inner headroom ≥ 8 voxels for a 1 m colonist and a
     doorway at least as wide as its route disc.
4. **Construction stock** (Astra 9):
   - a blueprint holds its supplied stock per cell until the cell is built;
   - a built cell keeps its embodied stock in the building record;
   - cancelling a blueprint sets its supplied stock down as loose items at the site;
   - digging a built cell returns its embodied stock as a load, with no loss in P1;
   - a wall cell's cost in stock is a knob that §8 Q3 sets.
5. **Buildings** are entities pinned to a cell (`Buildings`, `colony/lib.rs:184-196`). Their looks are
   interim, named as interim, until Wrysk picks.

### 2.7 Godot and the renderer

1. **Colony mode turns the free camera on.** Today's view stays the ambient default.
2. **Tools, drags and the panels** follow his answer to §8 Q2. The recommended flow is there.
3. **Godot reaches the colony through a new `edit(json) -> Variant` binding:**
   - `{"colony": {"op": "designate" | "cancel" | "blueprint" | "spawn" | "unlock", …}}` writes;
   - `query("colony")`, `query("colonist", {id})` and `query("patch", {box})` read.
4. **The drag payload is frozen in CONTRACT's query types** (Astra 21):
   `{"colony": {"op": "designate", "kind": …, "box": {"x": [x0, len], "y": [y0, y1], "z": [z0, z1]},
   "layer": "top" | "slice", "face": [nx, ny, nz]}}`.
   - x is a canonical wrapped interval, a start and a length, so a box across the seam is one box.
   - WRAP-APP (2026-10-23): z is now `[z0, len]` like x on every world (it crosses its seam only on a torus); the fixtures are regenerated.
   - The bounds are inclusive.
   - The layer is explicit: the top face under the box, or a slice at the picked height.
   - The face normal says where a build goes when it is placed on a face.
   - A tool consumes its clicks before inspect and pan. A drag that ends off the world is cancelled.
   - UI-SHELL's gdscript test and SESSION-COLONY's Rust test read the same fixture files, which
     CONTRACT writes from the real types.
5. **The marks** (Astra 18).
   - After each Commit that changes them, the colony publishes an immutable, versioned `ColonyMarks`:
     designations, blueprint ghosts, pending cells, loose items, stores and workbenches.
   - The live hook (`gpu/hosted.rs:2187-2198`) passes it to the snapshot beside the three views
     (`gpu/snapshot.rs:317`), and the pack hands it to the render thread. A skipped snapshot simply
     carries the newer version.
   - The terrain contract, `(world_id, from-version, bricks)` (`gpu/snapshot.rs:31-43`), is untouched:
     marks never dirty terrain bricks.
   - Godot's drag preview stays its own (`free_set_preview`) and never enters the snapshot.
   - The renderer's marks pass draws them (MARKS).

### 2.8 The save

- **Four bumps, each with one owner** (Astra 12):

  | Layer | Schema | Owner | Why |
  | --- | --- | --- | --- |
  | colony | `COLONY_SCHEMA` 1 → 2 (`colony/lib.rs:64`) | CONTRACT | every record P1 needs |
  | animals | fauna `SCHEMA` 97 → 98 (`fauna/snapshot.rs:240`) | CONTRACT, after COLONIST-BODY's 96 → 97 | `swallowed_colony` |
  | plants | flora `SCHEMA` 44 → 45 (`flora/snapshot.rs:85`) | FLORA-TAKE | the colony flows |
  | world | `SCHEMA` 27 → 28 (`voxel/snapshot.rs:61`) | MAT-BUILT | the wall and the door |

  No job slice changes a layout. One that has to bumps again and says so; J-CRAFT's cooked gut would
  (§7.7).
- **The records** (Astra 11), saved at the committed boundary, between ticks after Commit:
  - each stock with its owner;
  - each job's kind, phase, progress and generation;
  - pending ops, receipts not yet read, and reservations;
  - designations, and blueprints with supplied and embodied stock;
  - the ledger and the next flush tick.
- **Loading:**
  - every check runs before the first write, as `colony/lib.rs:677-741` does now;
  - every cross-reference must resolve;
  - derived indices and route epochs are rebuilt, never loaded;
  - **no carry is discarded:** a colonist record whose body no longer stands (today dropped with its
    carry, `colony/lib.rs:784-814`) sets its carry down as a loose item at the record's saved pose,
    and is counted.
- **Fresh worlds.** The mature starts EXIT-RUNS uses are founded after the last schema-affecting
  merge (FOUND-STARTS).

### 2.9 Headless play

- **`voxel_census colony=SPEC.toml`** runs a scripted manager, beside `harvest=` (`voxel_census.rs:939`, `:1019`). It:
  - spawns N colonists at a minute;
  - places blueprints;
  - designates by rule each minute.
- **Grants are booked.** A dev grant books `granted_in`, an external input, so a manager that grants
  stock can't pass for a colony that works.
- **The three rules:**
  - **greedy:** every fruit stand and crowned vaulttree within R;
  - **careful:** a cap per hour, refuges left;
  - **no-shelter:** never builds the shelter.
- **Census columns:** colonists alive, deaths by cause, jobs done by kind, idle colonist-minutes, store
  stocks, the colony ledger and the cross-layer equalities.

### 2.10 Requests, receipts and the flush: the transaction rule

1. **An op** has:
   - a stable id (from `ColonyIds`);
   - its colonist and that colonist's job generation;
   - a canonical cell or site, with x wrapped;
   - for a cell op, the material it expects to find;
   - the stock it moves;
   - a state: pending, committed, or rejected with a reason.
2. **The op owns its stock while it is pending.** The stock moves into the op when it is requested.
   - Cancelling before the flush, a rejection, or the claimant's death returns the stock to the
     claimant's carry if the claimant stands and has room. Otherwise it becomes a loose item at the
     op's site.
   - A committed op's stock goes where the op says: a built cell, a store lot, the plants.
3. **One pending op per cell.** A second request for a cell that already has a pending op is refused at
   once (`CellBusy`), so two digs of one cell can't make two loads.
4. **At Commit, each op is checked and then applied whole.** The checks:
   - the cell is in range;
   - its material is still the expected one;
   - no wildlife stands in it (§2.6);
   - a cell being filled holds no free water (`Flooded`);
   - the colonist still holds the job generation, and for takes, the checks of §2.3.

   Then the world write, the debit and the credit happen together, and one receipt is written.
   `World::apply_batch` returns only aggregate counts and skips out-of-range cells
   (`voxel/world.rs:1915-1960`), so the per-op checks are the colony's, made before the batch.
5. **Receipts are read once.** A job consumes its op's receipt by op id, and a replay of a consumed
   receipt does nothing. A pending op is never sent again: a retry is a new op.

### 2.11 Digging: what the dug face holds

1. **Today a dig deletes the face's life.** The plants' next step books every stand, litter, dead wood,
   carrion, film, mineral and seed bank on a site that lost its support as `removed_*_out`
   (`flora/step.rs:568-639`). The books close, but the matter leaves the world.
2. **P1 keeps it** (Astra 7). Before the flush writes a dig, the commit takes the face's parcel out
   through FLORA-TAKE's `excavate(site)`, booked as `colony_*_out`, so the next plant step finds
   nothing to prune. A living stand on the face dies into the parcel, with its organic matter, mineral
   and energy.
3. **The parcel rides with the spoil** (`Cells { parcel }`). The dump sets it back on the dump's top
   face through `deposit_recycled`, as litter, dead wood and carrion, booked `colony_*_in`. What the
   seeds do there is §8 Q6.
4. **No fresh mineral.** Newly exposed faces (a hole's floor and walls) and new dump faces get ground
   entries with no seeded mineral at the flush, so the plants' lazy provisioning
   (`flora/step.rs:4213-4224`) never adds mineral to them later. A fresh hole is bare.
5. **Water.**
   - A dug soil cell releases its pore water as free water in place (`SetMaterial`'s rule,
     `voxel/world.rs:79-95`).
   - A fill (a build or a dump) is refused on a cell holding free water (`Flooded`), so a colony edit
     never pushes standing water.
   - Pore water a fill can't keep is displaced in-world as today. Only an unreachable remainder is
     booked `displaced_out` (`voxel/water.rs:3439-3445`), the world's booked sink.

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
- **File owners.** A slice edits only the files the owner table below gives it.

**Lanes.**
- "Opus high" is `opus-high`, and "Opus, effort xhigh" is `opus-high` with the Agent `effort` parameter set to xhigh.
- `renderer-worker` is Opus high.
- Codex is `gpt-6.1-sol` through codex-lane, with Codex trailers only.

### Wave 0: in flight tonight (planned on, not planned here)

- **COLONIST-BODY**, the colonist lineage. It brings:
  - its knobs;
  - a god-tool spawn of a *new* body;
  - a whole-web budget;
  - a labd probe of 6 colonists × 4 seeds × 3 h;
  - fauna `SCHEMA` 96 → 97.

  Its read feeds §8 Q1. **CONTRACT branches after its code merges**, because both touch `colony/lib.rs`, `sim/lib.rs` and the fauna snapshot. The probe's read can come later.
- **PATH-EXPORT.** Local route export. Wide ≤ 20 ms and 512² ≤ 40 ms per 8×8×2 dig is its target. It owns `fauna/route_l0.rs` and the route section of `fauna/lib.rs` until it merges. DOOR-ROUTE follows it there, and CONTRACT's route step rebases onto it.
- **LIVE-512.** Its blocker list feeds §4.
- **SC2-STUDY.** It builds the three square map types as study options. Its sheets feed §8 Q5. Its finding that square maps still wrap in x goes to §4 (UNWRAP).
- **RENDER-FX-PLAN.** The particle slices. MARKS merges after their core.
- **The rest:** LAKE-SLEEP, WATER-SHADE-JOBS, FAUNA-GROW-2.

### 3.1 CONTRACT: the interface slice, first

**Why.** The job slices share a dispatcher, a commit, a codec, the stock types and the save records
(Astra 17). If each job slice adds its own variants to those files, Friday's jobs collide, and nothing
fixes the stock and transaction rules before the jobs depend on them. CONTRACT fixes those rules,
declares every P1 variant up front, and owns those files. A job slice then fills in only its own stub
module.

**Lane.** Opus, effort xhigh: `opus-high` with the Agent `effort` parameter set to xhigh. It is
judgment-dense and cross-system: schedules, conservation, the save and the route caches. The
`test-author` pass (Opus high) comes after it.

**Branch.** Off main after COLONIST-BODY merges. Step 3's route epoch rebases onto PATH-EXPORT; if
PATH-EXPORT is late, that step lands last.

**Size.** About 7 h, plus about 2 h for the test pass. Checkpoint 1 comes at about 2 h.

**It owns, in the colony crate** (`colony/lib.rs` split up):
- `lib.rs`: install, re-exports and the dev ops: `make_colonist`, `set_job`, `place_item` (now booked
  `granted_in`), `place_building`, and `request_cell` (a cell op with no job, for tests and the quick).
- `stock.rs`: `Stock` (§2.2), `StockId`, `Owner` (`Carry`, `Loose`, `StoreLot`, `Supplied`,
  `Embodied`, `Op`), exact `split` and `merge`, and the display units through knobs.
- `ledger.rs`: `ColonyLedger` (§2.2.7), and `held()` summed over every owner.
- `ops.rs`:
  - `Request`, with **every P1 variant declared**: `Take {site, stand}`, `Fell {stand}`,
    `Butcher {site}`, `Dig {cell}`, `Dump {cell}`, `Build {cell, material, blueprint}`, `SetDown`,
    `StoreIn`, `StoreOut`, `Feed {lot}` and `Return {site}`;
  - `OpId`, `Op`, `Receipt {op, outcome: Committed {amounts} | Rejected (reason)}`;
  - `PendingEdits`, a FIFO with its caps.
- `commit.rs`: the Commit dispatcher and the transaction rule (§2.10), one match over every `Request`
  variant. The `SetDown`, `StoreIn`, `StoreOut`, `Feed` and generic cell-op arms are implemented. The
  rest call `jobs::<kind>::commit_*` stubs that return `Rejected(Unsupported)`.
- `codec.rs`: `COLONY_SCHEMA` 2.
  - Records for every owner, and for every job kind's phase and generation (all nine kinds declared),
    the pending ops, unread receipts, reservations, designations, blueprints, the ledger and the next
    flush tick.
  - Validation before any write: one owner per stock, and every id resolves.
  - An orphan carry becomes a loose item at the record's saved pose, and is counted.
- `designate.rs`: `Designation`, the chunk index and `Blocked` (§2.3.6).
- `assign.rs`: the serial assignment pass (§2.3.2).
- `route.rs`: `RouteEpoch`, approach faces by `Site`, the capped field cache with deterministic
  eviction, the bounded nearest-work search, and node, edge and byte counters.
- `needs.rs`: `Needs` from the body, and the phase handshake (§2.5).
- `buildings.rs`: blueprint and building records, supplied and embodied stock, and the settlement for
  cancel and demolition.
- `marks.rs`: the `ColonyMarks` DTO (§2.7.5).
- `query.rs`: the serde types for `edit {"colony": …}` (with the drag payload, §2.7.4) and the replies
  to `query("colony")` and `query("colonist", {id})`. An example,
  `crates/cubarium-voxel-colony/examples/colony_fixtures.rs`, writes
  `game/tests/colony_fixtures/*.json` from them, including a box across the seam and an elevated face.
- `jobs/mod.rs`: `Job {kind, phase, generation}`, the job table and the plan dispatch.
  - `jobs/haul.rs`, **the reference job**, is fully implemented: carry a loose item to a store with
    room, a blueprint site or a dump. It replaces the probe `Take`. `WalkTo` stays as a probe.
  - `jobs/{gather, eat, sleep, dig, build, fell, hunt, butcher, craft}.rs` are stubs that plan nothing.
    Each job slice edits only its own stub.

**It owns, elsewhere:**
- `sim/lib.rs`: `TickPhase::Commit` in all four schedules (§2.1.3); `sys_colony_commit`, an exclusive
  system that takes the world and the plants by resource scope; the flush clock in ticks; the plants'
  view and the prepared route epoch handed to the boundary; `Sim::colony_marks()`.
- `sim/staged.rs`: `Residuals.colony` and the cross-layer equalities (§2.2.8), with
  `flows::flora(&FloraView)` a stub returning zero until FLORA-TAKE fills it at its merge.
- `fauna/ecs.rs`:
  - `ExtView` carries the prepared colonist graph and its epoch, prepared once per boundary through
    the crate's `routes`;
  - `ExtLane::strike_intent(hunter, prey)` puts an intent in a per-tick queue that the act drains. The
    resolution is J-WOOD-MEAT's, in `fauna/step/act.rs`. The queue is drained within the tick, so it
    is never saved;
  - `Fauna::colony_lane` for Commit, with `feed(id, food, Taken) -> Taken`, bounded by the stomach's
    room.
- `fauna/step/maintenance.rs`: `swallow_bounded`, which is `swallow` capped at the stomach's room,
  booking `swallowed` and `swallowed_colony`.
- `fauna/lib.rs` (the `FaunaLedger` struct only) and `fauna/snapshot.rs`: `swallowed_colony`, and
  `SCHEMA` 98.
- `crates/cubarium-voxel-colony/Cargo.toml`: the flora dependency.
- **Knobs, each with a registry row:** `colony.edit_period_s`, `colony.flush_max_cells`,
  `colony.flush_max_chunks`, `colony.occupied_retry_s`, `colony.route_fields_max`,
  `colony.work_search_steps`, `colony.blocked_after_s`, `colony.yield_hold_s`, and the per-item
  display units. `design/parameters.md` is regenerated.

**It does not:** touch voxel, flora, the renderer, session or Godot; implement any job but haul;
change any look.

**Checkpoints:**
1. **Types (~2 h):** stock, ops and receipts, records, the query and edit DTOs, the marks DTO and the
   job stubs. It compiles, and the fixtures are written. This is committed on the branch, not merged
   alone, so that UI-SHELL, MARKS and SESSION-COLONY can read the shapes.
2. **The commit (~3 h):** the Commit phase, the transaction rule and the flush queue, haul and the
   store ops, the ledger and the residuals.
3. **The rest (~2 h):** the codec and reload; the route epoch and approach faces (after PATH-EXPORT);
   the assignment pass; the marks producer. It prints node, edge and field-byte counts for the
   colonist graph on the wide world.

**Tests** (`test-author`, after; derived from §2's rules, never from current output):
1. **Commit point.** A request made at tick t's boundary commits exactly once, in tick t's Commit,
   before `Sample`. A sampler sees the transfer at tick t through `step()` on the chained,
   overlapped (1 and >1 threads) and frozen-water schedules, and through `step_static()`.
2. **Equality.** On the static and frozen-water schedules, with colonists hauling and a pending cell
   op, 1 vs 12 threads over a few hundred ticks: colony save bytes and fauna snapshot bytes are equal.
   On the live schedules: conservation only.
3. **Transactions.**
   - A second op on a cell with a pending op is `CellBusy`.
   - A cancel before the flush returns the reserved stock to the carrier, or loose at the cell if the
     carrier is gone, and the op never places.
   - An expected-material mismatch is rejected, and its stock returns.
   - An animal standing in a cell turning solid defers the op, then it is refused.
   - Each accepted op has one receipt, and a replayed receipt changes nothing.
4. **Stocks.** Split and merge conserve every component (a property test over random sequences). A
   store never passes its capacity with inbound room reserved. The validator catches a stock with two
   owners.
5. **Reload.** Save at the committed boundary with a carry in transit, a pending op, a supplied
   blueprint and reservations; load and continue K ticks on the static schedule. It equals the run
   that was never saved. An orphan carry comes back as a loose item at the saved pose. A missing
   cross-reference is refused before any write. Schema 1 is refused.
6. **Route epoch.** The colony's prepared graph and approach-face cache are invalidated when the solid
   version moves, and not otherwise. A missing graph is `RouteNotReady`, not unreachable.
7. **Assignment.** Three idle colonists and two equidistant jobs: distinct targets, ties to the lower
   designation id, and a lost reservation doesn't drop other work.
8. **Audit.** A colony → fauna feed books both sides of its equality. An injected mismatch is
   reported by `out_of`.
9. **Marks.** The version moves only on a committed change. A blueprint's ghost goes in the same
   commit as its cell.
10. **Feeding.** What `feed` accepts is at most the stomach's room. It books `swallowed` and
    `swallowed_colony` equally, and a refusal leaves the lot with its owner.

**Checks.**
- `cargo nextest run -p cubarium-voxel-colony -p cubarium-voxel-sim -p cubarium-voxel-fauna`, once.
- Both cargo checks.
- **`lab quick` on the wide world, 20 sim-min:** 6 colonists (COLONIST-BODY's spawn); granted loose
  items hauled to a dev-placed store; `request_cell` ops flushed under the caps; residuals and
  equalities within tolerance; the route counters printed.

**It hands back:** the branch, the checkpoint commits, the route counters, and the labd job id.

**Beside CONTRACT on Thursday, and what waits for it:**
- **Run in parallel with it:** MAT-BUILT, FLORA-TAKE (it merges after CONTRACT) and NOTICES from the
  start; UI-SHELL and MARKS from its checkpoint 1; DOOR-ROUTE once PATH-EXPORT and MAT-BUILT are
  merged.
- **Wait for it to merge:** J-GATHER, J-DIG-BUILD, J-WOOD-MEAT, SESSION-COLONY and CENSUS-COLONY, plus
  the merges of FLORA-TAKE and MARKS.

### Wave 1: Thursday, in parallel

| Slice | Lane | Files | Check |
| --- | --- | --- | --- |
| **CONTRACT** | Opus, effort xhigh | §3.1 | §3.1 |
| **MAT-BUILT** | Opus high | **Terrain:** `voxel/material.rs` (`Wall` = 4, `Door` = 5, both solid; a `passage()` class; `[world.materials.wall]` and `[world.materials.door]`; every match arm across the crates); `voxel/edit_log.rs` (a flip is a passage-class change); `voxel/water.rs` (each material's water rule); `voxel/snapshot.rs:61` (`SCHEMA` 28). **Plants:** the establishment paths (`flora/step.rs`, `flora/seeds.rs`, `flora/groundcover_spread.rs`, `flora/cover.rs`): nothing roots on a wall or a door. Not `flora/lib.rs`, which is FLORA-TAKE's. **Renderer palette:** `gpu/palette.rs`, the bricks and mesh material tables, `crates/cubarium/src/voxel/present.rs`. **Names:** `session/lib.rs:105`; console `m` names (`session/console.rs:470-480`); `game/README.md` codes. **Never:** the generator never places either material | **Tests** (test-author): water conserved through set-material to and from each; nothing establishes on either; Air→Door and Door→Wall move the solid version; a door stops water and a body. **First checkpoint:** a sheet of three interim wall looks and three door looks for §8 Q3, built in a headless free-camera test scene (`art/gen/runs/mat-built-2026-10-22/wall-looks.png`). **Physics knobs:** interim values until Q3, and a knob change after it, with no new schema |
| **FLORA-TAKE** | Codex high | `flora/lib.rs`: the `colony_*_out` and `colony_*_in` ledger flows; `book_to_colony(Taken)`; `fell_stand(id) -> Felled { wood, litter, dead_wood }`, split by knob fractions; `excavate(site) -> DugParcel` (stands, litter, dead wood, carrion, film, mineral and seed banks, booked `colony_*_out`); `expose(sites)` (ground entries with no mineral); `return_from_colony(site, parcel)` through `deposit_recycled`, with the seeds by a knob that §8 Q6 sets. `flora/edit.rs`; `flora/snapshot.rs` (`SCHEMA` 45); registry rows. **At its merge, after CONTRACT:** fills `flows::flora` in `sim/staged.rs` | **Tests** (test-author): a fell's three parts sum to the stand; a wet face with seeds and carrion, excavated and returned, conserves each component and adds no mineral; a refused return keeps the parcel; after `excavate` the plants' prune books nothing more for that site (pattern: `crates/cubarium-voxel-flora/tests/harvest_export.rs`). **Run:** `cargo nextest run -p cubarium-voxel-flora` once |
| **UI-SHELL** (SUPERSEDED 2026-10-22: Wrysk replaced the tool bar and box drags in the orders thread; now ORDERS-BRUSH + ORDERS-UI-SHELL, brief `/home/wrysk/.claude/jobs/56b379dc/tmp/brief-orders-ui.md`) | Opus high (new UI) | **New:** `game/ui/colony/` (`colony_hud.tscn` and `.gd`: tool bar, colonist bar, patch panel, blocked chips; neon components as they are). **Edits:** `game/main.gd` (colony mode, `cell_clicked`), `game/world/world_view.gd` (a tool consumes its clicks before inspect and pan and turns left drag into CONTRACT's box payload; no tool, it pans as now; Esc or right click drops the tool; an off-world drag cancels). **Tests:** CONTRACT's `game/tests/colony_fixtures/*.json` (from its checkpoint 1); `game/tests/colony_hud_shots.gd` | **Shots:** headless, `scripts/hidden.sh godot … --script res://tests/colony_hud_shots.gd`, on the fixtures. **Test:** a gdscript check that drags, including one across the seam and one on an elevated face, yield the fixtures' payloads. **For Wrysk:** layout only; any look the kit lacks is named as interim |
| **MARKS** | renderer-worker | **Renderer:** new `crates/cubarium-gpu/src/wgpu_backend/render_core/marks.rs` and `shaders/rcore_marks.wgsl` (tinted cell tops and outlines, translucent ghost cells, small interim boxes for items and buildings; depth-tested against the mesh at MSAA 4×); one entry in `render_core.rs`'s pass order. **Plumbing:** `gpu/hosted.rs` (the post carries the sim's latest `ColonyMarks`); `gpu/snapshot.rs` (the snapshot holds it; terrain bricks untouched); `crates/cubarium-godot/src/renderer.rs` (`free_set_preview`) | **Kernels:** ≤ 160×90 first. **Parity:** with no marks, 0 px differ. **Marks:** skipped snapshots show the newest version; a blueprint's ghost is gone in the frame after its wall commits. **Cost:** frame time with 500 marks at normal and far zoom. **For Wrysk:** a stills sheet, interim look. **Merge:** rebased after the particle core and CONTRACT |
| **NOTICES** | Codex high | **New:** `session/watch.rs`, sampling the published snapshot each sim minute per watched box: lineage sightings and plant stocks by species, in a 3-h ring. **Edits:** `session/session.rs` (`query("patch", {box})`: stock now, change over 1 h, other eaters seen; notice rules → `Notice::say("colony", …)`). **Watched boxes:** Godot's patch selections and the store's surroundings; designation boxes from CONTRACT's query once SESSION-COLONY lands | **Tests** (test-author) on hand-built rows: "absent for 2 h where it was seen most hours", "stock below a third of an hour ago", one notice per event, no repeat. **Wording:** interim |

### Wave 2: Friday

| Slice | Lane | Files | Check |
| --- | --- | --- | --- |
| **J-GATHER** | Opus high | Its stubs only: `colony/jobs/gather.rs` (fruit from designated stands and vine faces, and dead wood; work time per unit by knob; `Request::Take` with the stand id), `colony/jobs/eat.rs` (`SeekingFood` → the store → a `Feed` request), `colony/jobs/sleep.rs` (`TravelToRest` → the shelter, then the body's own sleep) | **Tests** (test-author): taken = carried = stored for each component, and the cross-layer equalities hold; a wildlife bite and a take on one stand in one tick (wildlife first, a partial receipt); feeding stops at the stomach's room and the rest stays stored; a fleeing colonist keeps its load and resumes. **Labd quick:** 6 colonists, a dev-placed store, a gather designation; they gather, haul, store and eat for 30 sim-min; residuals and equalities |
| **J-DIG-BUILD** | Opus high | Its stubs: `colony/jobs/dig.rs` (an approach face within reach; work per cell by knob; a `Dig` op that excavates the face; rock gives stone loads and soil gives spoil with its parcel, both in cells; dump designations and `Dump` ops), `colony/jobs/build.rs` (supply through haul; a `Build` op per cell; the building's record on completion; cancel and demolition through CONTRACT's settlement). **New:** `colony/blueprints.rs` (store, workbench and shelter as cell templates, as data) | **Tests** (test-author): cells conserved (rock dug = stone held + stone built); a wet face with seeds and carrion through dig, carry and dump conserves every component and adds no mineral; cancelling a half-supplied blueprint returns its stock; a wall cell over a standing animal waits, then is refused; "missing materials" and "unreachable". **Labd quick:** a colony digs a bank and builds a shelter on a wide world. For dig, build, a flooded fill and two far-apart sites, each flush at the caps reports the worst tick and the 40-tick window, with `examples/terrain_edit_cost.rs`'s timers |
| **J-WOOD-MEAT** | Opus high | Its stubs: `colony/jobs/fell.rs` (a `Fell` op → `fell_stand` → wood loads at the stump), `colony/jobs/hunt.rs` (approach on the route; `strike_intent`; at the kill, hand on to `Butcher`), `colony/jobs/butcher.rs` (a `Butcher` op on the site's carrion pool → meat loads). **Fauna:** `fauna/step/act.rs` drains the strike-intent queue through the strike machine (`act.rs:1268-1319`, `:1387-1445`: cost, windup, lunge, contact, guard and armour, dodge, recovery), with keyed randomness and hits in serial order with wildlife's; a kill's cause is "colonist" | **Tests** (test-author): a colonist's strikes follow the machine (no hit every tick, none through a wall, dodge and armour apply); a carcass's carrion = meat taken + carrion left + what scavengers took; a Veilhound hunting a colonist is unchanged. **Labd quick:** hunt one frondgrazer, butcher, store |
| **DOOR-ROUTE** | Opus high | `fauna/route_l0.rs` and `fauna/encounter.rs` (the colonist lineage's L0 bits and standable faces treat a door as void; every other lineage sees it solid, as today); `fauna/body.rs` (the motor's solid test takes the same predicate); the route section of `fauna/lib.rs` (`passes_doors` on the route rule, true only for the colonist lineage). It starts once PATH-EXPORT and MAT-BUILT are merged | **Tests** (test-author), after warming every lineage's graph, through Air→Door→Air and Door→Wall: a Veilhound's graph has no path through the door, and its body can't step, fly or lunge through it; the colonist's graph and body pass; with no door the graphs are unchanged. PATH-EXPORT's oracle stays equal |
| **SESSION-COLONY** | Codex high | **Session:** `session/session.rs` (`{"colony": …}` edit ops into the colony's ops; the queries `colony` and `colonist {id}`, from CONTRACT's types). **Godot:** `crates/cubarium-godot/src/lib.rs` (`edit(json) -> Variant` with its reply). **Docs:** `game/README.md` API rows. **Tests:** `session/tests.rs` parses CONTRACT's fixture files | Session tests run once. No look change |
| **CENSUS-COLONY** | Codex high | **New:** `crates/cubarium/examples/support/colony_manager.rs` (spec TOML: spawn, blueprints, rule per minute; grants booked `granted_in`). **Edits:** `voxel_census.rs` (a hook beside `harvest`; the colony columns of §2.9) | **Labd quick:** 20 sim-min, greedy rule, 6 colonists. Rows written, the liveness check passes |

**Friday night: FOUND-STARTS** (the parent, on labd). The four mature starts (wide world, seeds 1–4,
about m360) are founded on main once CONTRACT, FLORA-TAKE and MAT-BUILT have merged. That is Thursday
night if all three land then. A later layout change means founding them again, about 1–2 h on labd.

### Wave 3: Saturday

| Slice | Lane | Files | Check |
| --- | --- | --- | --- |
| **LOOP-CHECK** | Opus medium | None new: CENSUS-COLONY's manager with a spec that walks the ordinary loop | **Labd quick,** wide world, 6 colonists, 60 sim-min: designate → gather → haul → build a shelter with a door → eat from the store → sleep in the shelter, with every grant booked. A Veilhound placed outside the shelter never enters it. Residuals and equalities hold. Idle colonist-minutes are counted. This gates EXIT-RUNS and the shelter arm |
| **UI-LIVE** | Opus high (new UI) | **Godot:** `game/ui/colony/*` (tools → `session.edit`; colonist bar from `query("colony")`; patch panel from `query("patch")`; blocked reasons; 1× and 3× buttons through `set_speed`; dev menu: spawn colonists, grant unlocks); `game/main.gd`; `game/world/world_view.gd` (preview marks) | **Headless app session** under `scripts/hidden.sh` on a saved wide world, on the real loop (J-GATHER and J-DIG-BUILD merged): designate, and the colonists work. **For Wrysk:** stills plus a 3-min MP4 at 3×. **Extension:** he rebuilds it himself, or the worker does while his app is down |
| **SC5-BENCH** | Opus medium | **New:** `crates/cubarium-voxel-sim/examples/colony_cost.rs` (per-stage ms: route preparation, assignment, plan and apply, route fields, Commit and the flush, the colonists' own senses and act) | **Labd:** 6, 24 and 100 colonists on the wide world at 2, 6 and 12 threads; 100 idle claimants with dispersed jobs; an edit or a flood that invalidates warm routes. Then name the lever if a colonist costs more than about 0.1 ms (§4) |
| **COLONIST-LOOK** (after §8 Q4) | Codex medium | **Model:** the chosen block-out promoted to the colonist lineage's model (the `colonist_models.py` script on `colonist-rough`, a0419aab), plus its coat in `crates/cubarium/src/voxel/colours.rs` | **Still:** `voxel_specimens --lineup` beside the animals. **For Wrysk:** the still |
| **J-CRAFT** (only if §8 Q2 keeps craft) | Opus high | Its stub `colony/jobs/craft.rs` (one recipe: a meal from fruit and meat lots, burning wood fuel at the workbench); the gut's cooked share in `fauna/step/maintenance.rs`, a fauna bump (99). The fuel's organic matter and energy leave as `burned_out`; its mineral goes to the bench's face as ash, through a `Return` op | **Tests** (test-author): the recipe conserves each component; a meal's parts digest in their own pools, cooked ones at the cooked rate; fuel is never booked both burned and returned. It merges only after EXIT-RUNS is submitted, since its bump would orphan the mature starts |

### Wave 4: Saturday to Sunday

- **EXIT-RUNS** (Opus medium; needs §8 Q1's answer and LOOP-CHECK).
  1. **Budget first.** Write the whole-web budget and the predicted outcome per arm, from the harvest budget's numbers and the answer to Q1, before anything runs.
  2. **Then labd, staged** (segment 25, check_min 3, liveness):
     - wide world, seeds 1–4, from FOUND-STARTS;
     - 6 colonists, unless Q1 says otherwise;
     - arms: control (no colony), greedy, careful, no-shelter;
     - 270 sim-min each, which is the roadmap's "90 minutes at 3×".
  3. **The read**, each arm against its control:
     - loftstriders and seedporters;
     - colonist deaths by cause, and Veilhound kills;
     - the grove's stocks;
     - idle colonist-minutes;
     - the colony residual and the cross-layer equalities.
  4. **One arm saves and reloads** in transit, at a supplied build and with a flush pending. Ownership of every stock, and the next receipts, match the same arm without the reload.
- **PLAY-CHECK** (the parent). Wrysk's one-liner to found a wide world in colony mode and play it. Stills and the MP4.
- **Astra review** at the P1 milestone. It is read-only, at the parent's call.

### File owners and merge order

**One owner per shared file** (Astra 17):

| File(s) | Owner | Others |
| --- | --- | --- |
| `colony/jobs/mod.rs` (the dispatcher), `colony/commit.rs`, `colony/codec.rs`, `colony/ops.rs`, `colony/stock.rs`, `colony/ledger.rs` | CONTRACT | Job slices write only their own `colony/jobs/<kind>.rs` stub; J-DIG-BUILD adds `colony/blueprints.rs` |
| `colony/query.rs`, `colony/marks.rs` | CONTRACT | SESSION-COLONY, MARKS and UI-SHELL read them |
| `sim/lib.rs` | CONTRACT | none in P1 |
| `sim/staged.rs` | CONTRACT | FLORA-TAKE fills `flows::flora` at its merge |
| `fauna/ecs.rs`, `fauna/step/maintenance.rs`, `FaunaLedger` in `fauna/lib.rs`, `fauna/snapshot.rs` | CONTRACT, after COLONIST-BODY | J-CRAFT (cooked share, after EXIT-RUNS) |
| `fauna/step/act.rs` | J-WOOD-MEAT | none |
| `fauna/route_l0.rs`, `fauna/encounter.rs`, the motor in `fauna/body.rs`, the route section of `fauna/lib.rs` | PATH-EXPORT, then DOOR-ROUTE | CONTRACT only calls `routes`, from `fauna/ecs.rs` |
| `flora/lib.rs`, `flora/edit.rs`, `flora/snapshot.rs` | FLORA-TAKE | none |
| `flora/step.rs`, `flora/seeds.rs`, `flora/groundcover_spread.rs`, `flora/cover.rs` (establishment) | MAT-BUILT | none |
| `voxel/material.rs`, `voxel/edit_log.rs`, `voxel/water.rs`, `voxel/snapshot.rs` | MAT-BUILT | none |
| `session/session.rs` | NOTICES, then SESSION-COLONY | different match arms; NOTICES merges first |
| `game/ui/colony/*`, `game/main.gd`, `game/world/world_view.gd` | UI-SHELL, then UI-LIVE | none |
| `gpu/hosted.rs`, `gpu/snapshot.rs`, `render_core/marks.rs` | MARKS | one entry in `render_core.rs`'s pass list, after the particle core |
| `crates/cubarium/examples/voxel_census.rs`, `support/colony_manager.rs` | CENSUS-COLONY | LOOP-CHECK and EXIT-RUNS add spec files only |
| `design/parameters.md` | each slice that adds knobs regenerates it | the parent regenerates it again at each merge |

**Merge order:**
1. **Thursday.** MAT-BUILT and NOTICES in either order. CONTRACT once its test pass is in. FLORA-TAKE after CONTRACT, filling the flows stub. UI-SHELL when done. MARKS after the particle core and CONTRACT.
2. **Friday.** J-GATHER, J-DIG-BUILD and J-WOOD-MEAT in any order: each touches only its own files. DOOR-ROUTE after PATH-EXPORT. SESSION-COLONY after NOTICES. CENSUS-COLONY.
3. **Saturday.** UI-LIVE after SESSION-COLONY and the jobs. J-CRAFT, if it runs, after EXIT-RUNS is submitted.

## 4. The scale lane for P1, and P4 prerequisites that can start now

**P1 needs:**
- **SC1, the edit footprint.** P1's budget is an edit batch that hitches ≤ ~100 ms, at most once a second, on the wide world.
  - **Today it isn't met at the max:** an 8×8×2 dig's worst tick is 93 ms over control on average and 122 ms at its max (§1).
  - **What gets it there:** PATH-EXPORT's route-graph target (≤ 20 ms against 79–99 ms of window now), and the flush's caps on cells and chunks (§2.1.4).
  - **Measured on P1's own edits:** J-DIG-BUILD measures dig, build, a flooded fill and widely separated sites, as both the worst tick and the 40-tick window.
  - **What's left is for 512²:** whole rebuilds of the scent graph (+15.5–22.6 ms per dig at 512²), root boxes (+5–10 ms), the litter graph (+3.7–11 ms) and plants' regather (23 ms at 512², per the colony ledger).
- **SC5, toward ~100 colonists.**
  - **Measure:** SC5-BENCH measures per-stage cost at 6, 24 and 100 colonists, plus 100 idle claimants and a route-breaking edit.
  - **Built in:** CONTRACT builds three levers in from the start: route fields shared per active destination and capped, one bounded search for the nearest work, and a chunk index for job search.
  - **Next if needed:** colonists' senses read colony knowledge (designations, stores, claims) instead of scanning, and the animal pool gets more threads.
  - **Target:** 100 colonists plus the wild web inside the 1× and 3× budgets (roadmap §6).

**P4 prerequisites that can run beside P1** (each off P1's files):

| Package | Lane | Starts | Note |
| --- | --- | --- | --- |
| **SC2-GEN** | Opus high | after SC2-STUDY; tuning after §8 Q5 | **Three map types**, chosen per world (central massif, crater round a lake, tilted plateau), promoted from the study flag to a world option. Each is built and tuned at 256² first, then at 512². Several smaller springs feed a river and lake system (roadmap §8, water on big maps). The colony picks its site on whichever type the world has. If he later narrows the set, a type drops without reworking the others. The massif and the crater need UNWRAP before their 512² tuning |
| **UNWRAP** *(superseded 2026-10-23 by WRAP-BOTH: Wrysk chose square worlds that wrap both ways, "yeah wrap both ways, go with A"; see design/wrap-both-ways-plan-2026-10-23.md)* | Opus, effort xhigh for its core; then per layer | after P1; before SC2-GEN tunes the massif and the crater at 512² | **The finding** (SC2-STUDY, fb652cf0 on `sc2-study`, the `MapKind` note in `crates/cubarium-voxel/src/terrarium.rs`): square maps still wrap in x, so the massif's and the crater's east and west edges are joined and their terrain doesn't match across that line. The plateau is today's ring on a square, so it matches. **The package:** bounded x edges as a world option (the strip keeps its ring), through water (exchange, pipes, spill and fall paths), fauna (routes and L0, motion, senses, scent, flight), flora (spread, seeds, sky cones, light), the renderer's ring laps and the free camera's picks, and the colony's steering. **Size:** a rough grep (`rem_euclid`, `wrap_x`, `wraps`) finds wrap handling on about 640 lines in about 175 files: voxel 129 lines in 17 files, fauna 286/80, flora 30/11, renderer 55/22, app 99/32, sim 29/6, session 12/3, rules 4/2, colony 3/1. That is about 3 worker-days, as four packages: UNWRAP-CORE (indexing and water; Opus xhigh), UNWRAP-FAUNA (Opus high), UNWRAP-FLORA (Codex high) and UNWRAP-RENDER (renderer-worker) |
| **S8-QUERY** | Opus, effort xhigh | after PATH-EXPORT | L1/L2 queries for unbounded trips (pathfinding plan §0, S8). Colonists' long trips on 512² need it |
| **SC1-REST** | Opus high | Friday | Local scent graph, root boxes and litter graph on a dig (`fauna/scent.rs`, flora). Off P1's colony files. Merges before P4 |
| **FOUND-512** | Opus medium | after LIVE-512's read | Founding takes 207–248 s at 512² (`…/readout/cost-512.txt` header); profile it and cut the largest phase (placing 56 s, lake rest 52 s) |
| **CHUNK-PLAN** | Opus, effort xhigh (plan doc) | Saturday | Chunked terrain storage, coherent chunked saves and sparse free water (engine lesson 2), sized against LIVE-512's RSS and save peaks |

SC1-REST touches `fauna/scent.rs` and flora's root boxes and litter graph. Those are not P1 files,
but it must not touch `flora/lib.rs` before FLORA-TAKE merges.

## 5. Schedule and critical path

**Thursday:**
- **Wrysk:** the morning questions (§8 Q1–Q3); Q6 by Friday morning.
- **Merges:** COLONIST-BODY, PATH-EXPORT, LIVE-512, SC2-STUDY.
- **Wave 1:**
  - CONTRACT starts as soon as COLONIST-BODY is merged;
  - beside it from the start: MAT-BUILT, FLORA-TAKE and NOTICES;
  - from CONTRACT's checkpoint 1 (about 2 h in): UI-SHELL and MARKS;
  - DOOR-ROUTE once PATH-EXPORT and MAT-BUILT are merged.

  That is up to seven workers, plus test-author passes as each lands.
- **Evening merges:** MAT-BUILT, NOTICES, CONTRACT (after its test pass), then FLORA-TAKE.
- **Night:** FOUND-STARTS, if CONTRACT, FLORA-TAKE and MAT-BUILT are all in.

**Friday:**
- **Wave 2:** J-GATHER, J-DIG-BUILD, J-WOOD-MEAT, SESSION-COLONY, CENSUS-COLONY, and DOOR-ROUTE if it hasn't started. SC1-REST and S8-QUERY start beside them if hands are free.
- **Merges:** UI-SHELL, and MARKS after the particle core.
- **Night:** FOUND-STARTS, if it didn't run on Thursday.

**Saturday:**
- **Morning:** LOOP-CHECK.
- **Then EXIT-RUNS:** the budget, then the submission, which is about 3 h of wall time on the desktop and eidolon together.
- **Beside them:** UI-LIVE, SC5-BENCH and COLONIST-LOOK. J-CRAFT only if Q2 keeps craft, after the submission.

**Sunday:** the read of the exit runs, fixes, PLAY-CHECK, and Wrysk playing it.

**The critical path:** COLONIST-BODY → CONTRACT (~9 h with its test pass) → J-DIG-BUILD (~7 h with
tests; the longest of Friday's three jobs) → LOOP-CHECK (~3 h) → EXIT-RUNS (~5 h with the runs) →
fixes. With merges, that is about 30 worker-hours. J-GATHER and J-WOOD-MEAT run beside J-DIG-BUILD;
FOUND-STARTS and DOOR-ROUTE beside them, off the path unless they are late.

**What slips it:**
- CONTRACT running long: every job waits on it;
- DOOR-ROUTE late, since LOOP-CHECK needs its door;
- a layout change after FOUND-STARTS, which means founding again (about 1–2 h);
- an exit-run arm that fails its liveness check;
- Q1 answered after Saturday morning.

**Cutting, if time runs short**, in this order:
1. J-CRAFT (meals), which is already conditional on Q2;
2. the notice rules beyond the first two;
3. the no-shelter arm;
4. SC5-BENCH's 100-colonist arms.

The transaction rule, reload continuation and a working shelter stay on the critical path.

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

1. **Colony writes land in a Commit phase in every schedule**, after the barrier and before the clock and the observers, never inside the boundary. Terrain edits flush in capped batches once per `colony.edit_period_s` (1 s), on the sim's tick clock.
2. **Items carry the sim's stock, each with exactly one owner**, never kilograms. The UI shows item units through knobs.
3. **The transaction rule** (§2.10): an op owns its stock while pending, one pending op per cell, each op checked and applied whole at Commit, one receipt per op, read once.
4. **Wildlife eats first.** The colony takes at Commit what is left, in colonist id order, and books only what the take returned (§2.3).
5. **A dug face keeps its life.** Its parcel rides with the spoil to the dump (§2.11). Faces the colony makes get no fresh mineral. A fill refuses standing water.
6. **Hunting runs the predator's strike machine** through a strike intent: cost, windup, lunge, contact, guard, dodge and recovery, with keyed randomness and hits in serial order with wildlife's. It never uses `predation::apply_hit`, which is a between-ticks tool lane taking precomputed damage (`fauna/predation.rs:308-321`). Meat is butchered from the site's carrion pool.
7. **Food lots keep their food class.** A meal is a list of class lots with a cooked flag. For "cooked" to change anything, the gut has to know it, which is an animal-save change; so J-CRAFT runs only if §8 Q2 keeps craft, and merges only after the exit runs are submitted.
8. **A door is solid to everything but the colonist lineage**, which passes it by one predicate that its routes and its motor share. Passage-class flips move the solid version (§2.6). So a door also stops water and light.
9. **Colony mode turns the free camera on.** Today's view stays the ambient default.
10. **Assignment is one serial pass before planning**: the nearest reachable job by a bounded search, reservations with quantities and store room, ties by designation id.
11. **Eat and sleep come from the colonist's body**, with a handshake (§2.5). The colony adds only "from the store" and "in the shelter". Store feeding is bounded by the stomach's room at Commit and shares the body's feeding budget.
12. **Determinism is scoped:** exact equality on the static and frozen-water schedules, conservation and ordering on the live ones, and nothing across schedules.
13. **Each layout has one owner**, and the mature starts are founded after the last schema-affecting merge (§2.8).
14. **No carry is discarded.** A colonist record without a body sets its carry down at its saved pose.
15. **Dev grants are booked** as an external input (`granted_in`).
16. **The marks are a DTO** the sim publishes after Commit. They never touch terrain bricks.
17. **Water as a carried volume is the last P1 item.** Colonists drink by their own rules. A `WithdrawFree` world command and water loads (WATER-CARRY, Codex high) follow only if Sunday has room.
18. **Interim looks for marks, items, the store and the workbench are named as interim**, and each goes to Wrysk as a still.

## 8. Questions for Wrysk, one at a time, in blocking order

Each goes to him alone, in plain words, with its pictures or numbers, and the work waits for his answer.
The order is what each blocks soonest:
- Q1 sets COLONIST-BODY's defaults at its Thursday merge, and EXIT-RUNS can't start without it.
- Q2 is needed before UI-SHELL starts on Thursday, and it decides whether J-CRAFT runs.
- Q3 sets MAT-BUILT's physics knobs and palette, and J-DIG-BUILD's costs, on Friday.
- Q6 sets J-DIG-BUILD's default for the seeds on dug ground, on Friday.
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
- **Crafting costs more than first planned.** Astra's review found that a cooked meal only means
  something if the gut knows what was cooked, and that is a change to the animal save. It would have
  to land before the exit runs' test worlds are founded, or the runs go without it. Dropping craft now
  saves about a day. Without it, the workbench has no use in P1 yet.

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

**My recommendation: A, with eight jobs, crafting left for later.** The tool bar is the genre's habit
and the fastest to read. Craft is now the costliest job and the least tied to the exit, so it waits;
it can come back on Sunday for play, or in P2. The layout is a proposal; the look stays his.

**The question:** "Tool bar with drag boxes (A), click menus (B), or both (C)? And keep all nine jobs,
or drop crafting for now?"

### Q3. What the shelter walls are built from, and how the walls and the door look

**What's going on.**
- **A real material.** The shelter's walls are a new voxel material with real porosity, and they
  block light and routes.
- **The door.** It lets colonists through, and keeps everything else out: animals, water and light,
  like a wall. That is my engineering call (§2.6); it is the only way a door also stops a lunge or a
  flying body.
- **The sheet.** MAT-BUILT draws three interim wall candidates and three door candidates headless on
  one test scene, in a sheet with labels:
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

**The question:** "Which wall (timber A, stone B, earth C), and which of the looks on the sheet for the
wall and for the door?"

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
- **The seam.** On the massif and the crater, the map's east and west edges are still joined (the sim
  wraps in x), but their terrain doesn't match across that line. The sheets may show it as a cut.
  UNWRAP (§4) gives square maps real edges after P1, so the review is of each type's shape, not the
  cut.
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

### Q6. What happens to the seeds on ground the colonists dig?

**What's going on.**
- **Today a dig deletes the ground's life.** Any terrain edit books the plants, litter and seed bank
  on a face it takes away as gone from the world (`flora/step.rs:568-639`). A colony that digs all
  day would quietly destroy biomass.
- **P1 keeps it** (my engineering call, §2.11). A dug face's plants die into litter, which rides with
  the spoil and is set down on the spoil heap. A fresh hole starts bare: no new mineral appears in it,
  so nothing grows there until litter and seeds arrive.
- **The open part is the seed bank.** It can travel with the spoil, or not. Either way costs the same
  to build.

**Options, and what he'd see:**
- **A. The seeds travel with the spoil and can sprout.** Spoil heaps green over in a few sim-hours with
  whatever grew where the colonists dug; a dug meadow re-seeds the dump.
- **B. The seeds die with the plants.** They rot on the heap as litter. Heaps and holes stay bare until
  the plants' own spread reaches them.
- **C. Today's rule.** The face's life just leaves the world, and digging becomes a quiet way to
  remove biomass.

**My recommendation: A.** Nothing is lost, and a dig leaves a visible scar that heals. That fits his
"readable local damage, costly recovery".

**The question:** "When colonists dig up ground with plants on it, should its seeds ride along with
the soil and sprout on the spoil heap (A), rot there as litter (B), or vanish as they do today (C)?"

## 9. Risks

- **COLONIST-BODY slips.** CONTRACT can't start, and the critical path moves a day.
  - **Mitigation:** CONTRACT can begin on `make_colonist`'s placeholder colonists (an existing founder
    body, `colony/lib.rs:509`), and renumber its fauna bump when it rebases.
- **CONTRACT runs long.** Every job slice waits on it.
  - **Mitigation:** checkpoint 1 unblocks UI-SHELL, MARKS and SESSION-COLONY's parsing. If the parent
    judges checkpoint 2 stable, the job slices may branch from it and rebase, since they touch only
    their own stub files.
- **The boundary grows expensive.** Route fields on 640-column trips, and caves adding nodes, could
  cost more than the boundary's 0.03 ms.
  - **Mitigation:** one bounded search for assignment, capped fields for active destinations only,
    CONTRACT's counters on Thursday, and SC5-BENCH on Saturday.
- **Worker bugs look like scarcity** (roadmap §9): idle colonists, stale claims, endless retries.
  - **Mitigation:** blocked reasons, including "route not ready" and "waiting to commit", are in
    CONTRACT, and the exit read counts idle colonist-minutes per arm.
- **The audit drifts.** Three ledgers and a new one have to close together.
  - **Mitigation:** the colony residual and the three cross-layer equalities join the staged liveness
    check, so a drifting arm stops itself.
- **A layout changes after FOUND-STARTS.** The mature starts stop loading.
  - **Mitigation:** each layout has one owner (§2.8); job slices change none; founding again costs
    about 1–2 h on labd.
- **The solid door changes what a shelter does to water and light.** That is by design: a door that
  lets water through would be a separate material later.
- **`render_core.rs` conflicts** between MARKS and the particle slices.
  - **Mitigation:** MARKS keeps to its own module and one entry in the pass list, and merges second.
- **The pack rebalances.** Colonists on the prey lists change the Veilhound's balance.
  - **Mitigation:** EXIT-RUNS reads Veilhound kills against control. A drift is a finding for him, not
    something to tune quietly.
- **Q1 comes late.** EXIT-RUNS starts with the shipped scale and reruns once he answers.

## 10. Astra's review: dispositions

Each of Astra's 22 findings (`design/7_Research/astra-colony-p1-review-2026-10-21.md`) was checked
against main at `470155f3`. D = defect, R = risk. **Adopted 18, adapted 4, rejected 0.** No defect is
deferred.

| # | Astra | Checked in the code | Call | What the plan does now |
| --- | --- | --- | --- | --- |
| 1 | D: the commit after observers; `step_static` missed | True. Every schedule ends `Advance`, `Sample` (`sim/lib.rs:511-520`, `:557-575`, `:611`, `:620-631`); samplers sit in `Sample` (`:848-882`); `step_static` runs `StaticTick` directly (`:788-791`) | Adopt | `TickPhase::Commit` after `Settle`, before `Advance` and `Sample`, in all four schedules (§2.1.3); CONTRACT test 1 covers both entry points |
| 2 | R: thread-equality scope | True. The overlapped tick isn't byte-compared (`design/fauna-ecs-plan-2026-10-19.md:297-300`); the colony sees the plants mid-step there (`sim/lib.rs:1192-1199`, `:1325-1338`) and after the step on the chained tick (`:541-543`) | Adopt | Exact equality on static and frozen water; conservation and ordering on live; nothing across schedules; the flush clock in ticks (§2.1.5) |
| 3 | R: pending-edit ownership and receipts | True. `apply_batch` overwrites in order, skips out-of-range cells and returns aggregate counts (`voxel/world.rs:1915-1960`) | Adopt | The transaction rule: op ids, expected material, the op owns its stock, one pending op per cell, per-op checks and one receipt (§2.10) |
| 4 | R: wildlife competition; carcasses are site pools | True. A plant or site claim is always granted (`colony/lib.rs:453-458`); takes go by site, pro rata (`flora/lib.rs:6644-6686`); kills pool carrion at the site (`fauna/step/act.rs:1599-1609`); wildlife eats in the act (`sim/lib.rs:1143-1144`) | Adopt | Wildlife first, then colonists by id at Commit; re-checks at Commit; partial receipts; `Hunt` → `Butcher(site)` (§2.3.4–5) |
| 5 | D: door edits don't invalidate routes | True. A flip is solidity only (`voxel/edit_log.rs:73-75`, `:236-245`); caches and L0 key on it (`fauna/lib.rs:5798-5837`, `fauna/route_l0.rs:763-773`) | **Adapt** | Rather than a second invalidation path, the door is solid by default, so Air↔Door already flips; the flip widens to passage class, which covers Door↔Wall/Rock/Soil (MAT-BUILT). DOOR-ROUTE owns the L0 and cache files (§2.6.1) |
| 6 | D: a route graph doesn't stop a body | True. Motion checks solid overlap and water, not route permission (`fauna/step/act.rs:484-515`; `fauna/body.rs:3854-3935`) | Adopt | Solid by default stops wild steps, flights and lunges with no change to them; the colonist exception is one predicate shared by its routes and its motor (`fauna/body.rs:4184`); tests on moving, lunging and flying bodies (DOOR-ROUTE) |
| 7 | D: a dig destroys the face's stocks | True. Unsupported sites book everything out (`flora/step.rs:568-639`); new ground is provisioned (`:4213-4224`); unplaceable water is `displaced_out` (`voxel/water.rs:3439-3445`) | **Adapt** | Conserve it: `excavate` before the flush, the parcel rides with the spoil, colony-made faces get no fresh mineral, fills refuse standing water (§2.11). The seeds' fate is a gameplay choice, so it goes to Wrysk as Q6 |
| 8 | D: `deposit` creates mineral; no cross-layer check | True. `deposit` seeds `initial_mineral` and `deposit_recycled` doesn't (`flora/lib.rs:6939-6950`); each layer is checked only against itself (`sim/staged.rs:77-94`); `swallow` books `swallowed` (`fauna/step/maintenance.rs:1041-1059`) | Adopt | `deposit_recycled` only; a refused return stays with its owner; three cross-layer equalities per component, plus cells and m³ apart; `swallowed_colony` as a labelled subset (§2.2.5–8) |
| 9 | R: stock typing for stores, construction, salvage | True. A store is `BTreeMap<Item, f64>`; a building is kind and origin (`colony/lib.rs:162-192`) | Adopt | Tagged stocks with one owner; store lots with reserved room; supplied and embodied stock per cell; cancel and demolition rules; the fuel partitioned (§2.2, §2.6.4, J-CRAFT) |
| 10 | D: one aggregate meal loses its parts | True. `swallow` takes one `Food` (`maintenance.rs:1041-1045`); digestion is per class pool (`:1135-1166`) | **Adapt** | Lots keep their food class; a meal is a list of class lots with a cooked flag, frozen in CONTRACT's types. The cooked gut needs a fauna bump, so J-CRAFT is conditional on Q2 and merges after the exit runs are submitted (§7.7). What breaks without it: meals and the workbench's use, nothing else in P1 |
| 11 | R: reload continuation and orphan carries | True. Load drops a missing body's record with its carry (`colony/lib.rs:784-814`); departure sets it down (`:828-850`) | Adopt | The full owner graph, phases, ops, receipts, reservations and the flush clock saved at the committed boundary; orphans set down at the saved pose; save → load → continue fixtures (§2.8; CONTRACT test 5; EXIT-RUNS 4) |
| 12 | D: flora and fauna bumps missing | True. Both save positionally (`flora/snapshot.rs:85-107`; `fauna/snapshot.rs:19-25`, `:240`); COLONIST-BODY also takes fauna 97 | **Adapt** | Four bumps with named owners: colony and fauna by CONTRACT (not J-GATHER, since CONTRACT now owns the fauna ledger line), flora by FLORA-TAKE, world by MAT-BUILT; FOUND-STARTS after the last of them (§2.8) |
| 13 | R: route preparation and action sites | True. `ExtView` holds only bodies (`fauna/ecs.rs:651-692`); `routes_current` may be `None` and `routes` builds lazily (`fauna/lib.rs:5798-5823`) | Adopt | One preparation per boundary, an immutable epoch, approach faces as `Site`s, "route not ready" apart from "unreachable" (§2.4.1–2) |
| 14 | R: frozen planning vs nearest-first | True. Everyone plans before any claim; a losing claim drops the job (`colony/lib.rs:326-342`, `:363-369`) | Adopt | One serial assignment pass with quantities and store room, ties by designation id, before the plans (§2.3.2) |
| 15 | R: eat and sleep handshake | True. `hold` replaces the controller's action (`fauna/ecs.rs:720-729`); `swallow` doesn't bound intake and `gut_bite` does (`maintenance.rs:1041-1060`, `:1088-1101`) | Adopt | One driver per phase; flight preempts and keeps the carry; `Feed` bounded by the stomach's room at Commit; one feeding budget (§2.5) |
| 16 | D: `apply_hit` is not the strike rule | True. `apply_hit` is a between-ticks tool lane with precomputed damage (`fauna/predation.rs:308-321`); the machine is `strike_tick` and its contact (`fauna/step/act.rs:1268-1319`, `:1387-1445`) | Adopt | A strike intent queued through `ExtLane`, resolved by the internal machine in the act (CONTRACT's queue, J-WOOD-MEAT's resolution); tests for cadence and walls (§7.6) |
| 17 | D: slices not independent | True. MAT-BUILT and FLORA-TAKE both had flora; the jobs shared dispatcher, stock and save variants; haul sat in J-GATHER; UI-LIVE and EXIT-RUNS ran without the loop | Adopt | CONTRACT first, owning the shared files with every variant declared and job stubs (§3.1); the owner table; haul in CONTRACT; build + door → LOOP-CHECK → EXIT-RUNS; UI-LIVE on the real loop; MAT-BUILT's physics knobs after Q3 |
| 18 | R: MARKS has no colony producer | True. `colony_events` is the wild colonies' stream (`gpu/snapshot.rs:664`); `fill` takes three views (`:317`), fed by the live hook (`gpu/hosted.rs:2187-2198`) | Adopt | A versioned `ColonyMarks` DTO published after Commit, through the hook and snapshot; terrain bricks untouched; the tests for skipped snapshots and ghost removal (§2.7.5) |
| 19 | D: the 61k-node bound | True. Nodes are support faces at every height (`fauna/encounter.rs:63-85`); each field is a hash map over its reach (`:1869-1893`) | Adopt | Counts measured in CONTRACT; capped fields for active destinations only; one bounded search for assignment; SC5-BENCH's new arms (§2.4.3–5) |
| 20 | R: the flush doesn't bound the hitch | True. `apply_batch` handles water and soil per cell (`voxel/world.rs:1918-1925`); the readout's route figure is a 40-tick window sum, not the worst tick, and the 8×8×2 max is 122 ms (`cost-wide.txt`) | Adopt | Caps on cells and chunks per flush with a visible backlog; both measures stated (§1); J-DIG-BUILD measures dig, build, flooded and dispersed edits (§2.1.4, §4) |
| 21 | R: two picks don't define a volume | True. A click emits both an animal and a cell event; drag pans (`game/world/world_view.gd:647-672`) | Adopt | The frozen payload: wrapped x interval, inclusive bounds, explicit layer, face normal; tools consume clicks first; fixtures shared with the real parser (§2.7.4) |
| 22 | R: exit coverage without the loop | True. The roadmap's P1 exit includes the jobs and the no-loss reload (`design/colony-sim-roadmap-2026-10-19.md:202-227`) | Adopt | Mechanism fixtures in CONTRACT and each job's test pass; LOOP-CHECK before the arms, with grants booked; the shelter arm gated on build and door; cuts start with craft (§3, §5) |
