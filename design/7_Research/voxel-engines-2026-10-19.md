# VOXEL-ENGINES: Minecraft, Veloren, and what cubarium's colony sim can learn

2026-10-19. Research only. Veloren was read from a shallow sparse clone of gitlab.com/veloren/veloren
master at cb596f79 (2026-10-18), in
`/tmp/claude-1000/-home-wrysk-wryskware-cubarium/d842ff6a-b0a5-436a-962b-e3cb284d62d3/scratchpad/ext/veloren/src`.
Nothing in it was built or run. Veloren paths below are relative to that clone.

## 0. Cubarium today (verified)

- **One dense world.** `World` (crates/cubarium-voxel/src/world.rs:903) holds:
  - `material: Vec<Material>` (:908). Material is a u8 enum with 4 values, Air/Bedrock/Rock/Soil (material.rs:7-15).
  - `free: Vec<f64>` (:909), one f64 of free water per cell, dense.
  - `soil` pore buckets per column run (:912), plus the lumped aquifer (:913) and atmosphere (:919).
- **Derived caches, all world-wide** (serde-skipped):
  - `wet` active set (:952), `void_runs` (:959), `solid` (:964);
  - `sky_memo` (:974), `seep_sites` (:984), `solid_log` (:990).
  - `solid` is `SolidColumns { bits: Vec<u128> }` (:1090): one u128 per column, so a world can be at most 128 cells tall.
- **Edits.**
  - Every committed material change bumps `terrain_version` (:928). The only terrain write path once a world is built is `Command::SetMaterial { x, y, z, material }` (:81), which also displaces water.
  - `SolidLog` (edit_log.rs) is a ring of the last 4096 solidity flips (`SOLID_LOG_CAP`, :24). `since(v)` returns `None` once a reader has fallen too far behind, and that reader rebuilds globally.
  - The fauna route graph reads it (cubarium-voxel-fauna/src/lib.rs:5354, PATH-S3).
  - Four other consumers still rebuild whole on any edit: the live occupancy grid, the GPU snapshot, the lend, and the sky cache. See design/pathfinding-plan-2026-10-18.md §10 and the roadmap's capability table (design/colony-sim-roadmap-2026-10-19.md:142).
- **bevy_ecs.**
  - Only `cubarium-voxel-sim` uses it (crates/cubarium-voxel-sim/src/lib.rs:1-19): one bevy World holds the layers as resources (`VoxelWorld`, `LaggedWorld`, `SenseField`; lib.rs:115-180), and a Schedule runs the tick phases (:466-537).
  - Its own docs say there are no entities, "Nothing, yet". The voxel grid is "a dense resource and never one entity per voxel". Plants and animals live in their crates' sorted stores.
  - World edits from tools apply between ticks only (cubarium-voxel-sim/src/edit.rs:1-8).
- **Cell size varies by preset.** It is a per-world config value: `Config::voxel_m` defaults to 0.25 (config.rs:143). Presets: `small` 0.125, `default` and `wide` 0.25 (recipe.rs:1590-1615).
  - The roadmap says 512² is 64 × 64 m (roadmap:288), which means 0.125 m columns. I could not find the "640 × 96" world in the brief among these presets.
- **Scale arithmetic** (mine), for 512 × 512 × 72 = 18.9 M cells:
  - `material` is 19 MB, and dense `free` is 151 MB.
  - A save clone or a whole lend copy doubles that, and any world-wide rebuild walks all 18.9 M cells.

## 1. Minecraft (Java Edition)

**Storage.**
- A chunk is a 16-block-wide column cut into 16×16×16 sections (16×384×16 in the Overworld).
- Each section stores its block states as a **palette plus a bit-packed index array**:
  - the minimum bits per index, with a 4-bit floor;
  - indices do not span longs;
  - a single-entry palette has no data array at all ("that block fills the whole section").
- Biomes use their own small palette. Light is two 4-bit nibble arrays per section (BlockLight, SkyLight); BlockLight is omitted when no light reaches the section.
- Heightmaps are per chunk (MOTION_BLOCKING, WORLD_SURFACE and others).
- Scheduled ticks (`block_ticks`, `fluid_ticks`) are saved with the chunk. Sources: minecraft.wiki/w/Chunk_format.
- In memory the game's `PalettedContainer` switches strategy as a section's variety grows: single value, then a list, then a hash map, then a direct global ID. This is my knowledge of the decompiled code and was not re-verified here.

**Three kinds of thing** (minecraft.wiki/w/Block_entity):
- A **block state** is the block ID plus a few finite properties (facing, growth `age`, water `level`), packed into the palette. Crops, doors, stairs and fluid levels are all block states.
- A **block entity** is "an additional object associated with certain blocks" that holds data a state can't express: chest and furnace inventories, sign text. Some tick while loaded (hoppers, beehives).
- An **entity** is anything dynamic: mobs, dropped items, minecarts. Entities are stored per chunk but are free objects. Minecraft is not an ECS; entities are an OOP class hierarchy.

**How an edit propagates** (minecraft.wiki/w/Block_update):
- A change sends updates to the six face neighbours: "neighbor changed" for redstone-like logic and "post placement" for shape changes (stairs, fences) and attached blocks breaking.
- Updates chain depth-first. Each block decides whether to react, and many react by **scheduling a tick** instead of acting at once.
- Fluids are block states (`level` 0-7) driven by scheduled fluid ticks. Water is not conserved: sources are infinite. That is a design choice cubarium can't copy.
- Light is recomputed by a propagation queue that stops after 15 levels. The client marks the touched section, and its neighbours when the edit is on a border, for re-meshing. This is my knowledge, not on the cited page.

**Ticking** (minecraft.wiki/w/Tick):
- The game runs 20 ticks per second. Each tick runs scheduled block ticks, then fluid ticks (Java cap 65,536 per tick), then per-chunk work in random order (spawning, ice and snow, **random ticks**), then entities, then block entities.
- **Random ticks** are the growth mechanism. Each section gets `randomTickSpeed` (default 3) random cells per tick, and sections with nothing that responds are skipped. Crops, saplings, grass spread and leaf decay all hang off it.
  - The result is a median of about 47 s between ticks on a given block, at a cost proportional to sections, not to plants.
- **Simulation distance:** entity-ticking chunks near players tick fully. Mob spawning needs a player within about 128 blocks. Since 1.21.5 every fully loaded chunk gets random ticks whatever the player distance, but chunks far from any player are not loaded at all.

**Pathfinding.**
- Each mob runs its own bounded A* over block "path types": open, walkable, door, water, danger and so on. The search has a node budget and a follow range.
- The path is recomputed when it goes stale, or when a block changes near it. As I recall, the server keeps a set of navigating mobs and re-plans those whose path crosses a block whose collision shape changed. That is from the decompiled code; my search did not confirm it.
- Villagers find beds, workstations and bells through a **points-of-interest index**, kept per section and updated when a POI block is placed or broken. Again from my knowledge of the code. This is the closest Minecraft analogue to colony job lookup.

## 2. Veloren

**Terrain layout** (common/src/terrain/mod.rs, chonk.rs, volumes/chunk.rs):
- The world is a `TerrainGrid = VolGrid2d<TerrainChunk>` (mod.rs:270-271): a `HashMap<Vec2<i32>, Arc<Chonk>>` of loaded column chunks (vol_grid_2d.rs:23-29). Each `Arc` lets meshing threads and other readers share a chunk by reference, without copying it.
- A **Chonk** is a 32×32 column (`TERRAIN_CHUNK_BLOCKS_LG = 5`).
  - It holds `z_offset`, a stack of 32×32×16 **sub-chunks**, a uniform `below` block (e.g. rock), a uniform `above` block (air) and a `meta`.
  - Sub-chunks that are entirely `below` or `above` are drained and not stored (chonk.rs:19-60, 116-140).
- Each sub-chunk is a `Chunk` split into 256 groups of 4×4×4 voxels with a `[u8; 256]` index:
  - a group that is all the default voxel isn't stored;
  - the others are appended to one `Vec` (chunk.rs:14-48);
  - the stated rationale is cache residency of the index and cheap mostly-empty chunks.
- Zesterer's 2026-09-15 post calls this "a single-level index table" balancing "cache coherence and compression" with good random access (blog.jsbarretto.com/post/veloren).

**Block representation** (block.rs:36-60, 125-145; sprite/mod.rs:1-20):
- A `Block` is 4 bytes: a `BlockKind` u8 and 3 data bytes.
- Kinds are bit-aligned so hot tests are masks: `is_fluid` is `kind & 0xF0 == 0` (block.rs:78).
- Filled blocks use the 3 bytes as an RGB colour.
- Unfilled blocks (air, water) use them for a **sprite**: a category byte, per-category attribute bits, and a sprite ID.
  - Attributes include orientation, door open/closed, snow cover, a variation seed, and **plant growth stage** (`Growth`, 4 bits; sprite/mod.rs:275, 561).
  - So plants, furniture, doors, crops and loot nodes are not entities. They live inside the terrain array.

**Edits** (common/state/src/state.rs:62-123, 655-800):
- Systems write into a `BlockChange` resource, a `HashMap<pos, Block>` deduplicated per tick (`try_set` refuses a second write to the same position in a tick). `ScheduledBlockChange` (:84-107) is a timer queue for delayed edits such as regrowth.
- Once per tick, `apply_terrain_changes` drains both into the grid and records each `BlockDiff { wpos, old, new }`.
- It then builds **`TerrainChanges`** (:110): `new_chunks`, `modified_chunks`, `removed_chunks` and `modified_blocks`. Every dependent system reads that.
- It also does one ring of neighbour checks: sprites whose adjacency requirement broke (a torch losing its wall) are removed (:765-800).

**Remesh and light, client side** (voxygen/src/scene/terrain/mod.rs:925-1010, 793-810):
- For each modified block the client:
  - checks `skip_remesh(old, new)`: no remesh at all when opacity, liquidity, glow and sunlight are unchanged, and a colour-only change skips the neighbours;
  - otherwise queues the block's chunk plus the neighbour chunks within `MAX_LIGHT_DIST` (24 blocks, mesh/terrain.rs:32-34) for re-meshing on worker threads.
- Light is baked at mesh time. The code's own TODO says remeshing all neighbours is conservative because sunlight into cavities is non-local. That is the same problem as our sky cache.
- The source comment also wishes modified blocks were "grouped by chunk".

**ECS.**
- Veloren uses **specs** (Cargo.toml:224, a git pin at :241).
- Terrain is not entities: `TerrainGrid`, `BlockChange`, `ScheduledBlockChange` and `TerrainChanges` are ECS **resources** (state.rs:395-401).
- Players, NPCs, projectiles, items on the ground and other dynamic objects are entities. Players and NPCs share their components (Controller, physics, skills; blog post).

**World simulation (rtsim, rtsim/src/lib.rs:1-37).**
- rtsim is a separate, low-resolution model of the whole world. It "simulates the entire world – even areas outside of loaded chunks", with "tens of thousands of NPCs".
- It deliberately leaves items, combat, fine movement and physics to the ECS.
- Every loaded NPC has an rtsim "dual". Rules subscribe to events, for example `ReplenishResources` on `OnTick`, which regrows 8192 chunk resource cells per tick over a 1-hour period (rule/replenish_resources.rs).
- Detailed simulation exists only in chunks loaded around players.

**Pathfinding** (common/src/path.rs, astar.rs):
- There is no global navigation graph. Each agent's `Chaser` keeps an incremental `Astar` (path.rs:474-486). It polls with a `max_iters` budget that grows with path length (:1035-1059), so a long search spreads over several ticks.
- The route is dropped and re-planned when the target moves away from the route's end (:630-638).
- Walkability is read straight from blocks (`walkable`, :768), so terrain edits need no invalidation step.

**LoD and persistence.**
- The world is pre-generated at low resolution, which gives LoD terrain stand-ins at any distance. Trees and buildings have LoD object instances (common/src/lod.rs, server/src/lod.rs).
- Player edits are saved as **per-chunk diffs** (`HashMap<Vec3<i32>, Block>`, server/src/terrain_persistence.rs:235-236) laid over regenerated chunks. `apply_changes` replays them when a chunk is generated (:64).

**The "newly rewritten engine".** I found no recent Veloren engine rewrite. Searches (devblogs, changelog, GitLab, the 2026-09 blog post) show the 0.18.0 release (2026-01-23) and incremental work, still on specs and wgpu. The real rewrites are:
- **Early 2019:** the engine was rewritten from scratch. The original 2018 prototype is archived at gitlab.com/veloren/legacygame, and the Veloren book says "After rewriting the engine from scratch (old game can be found here)…". A 2020 interview dates it to "the start of 2019" (gamingonlinux.com/2020/06/interviewed-veloren…).
  - This is the closest match to "a baseline and then improved version". But the baseline was a short-lived prototype; it is not documented as a usable comparison, and I did not read it.
- **0.9 (2021-03):** the renderer moved to wgpu (CHANGELOG.md:1071).
- **About 2022-23:** "rtsim2" was a rewrite of the world simulation, tracked in devblogs 207 (2023-03) and 211 (2023-06). I did not find a clear merge announcement or stated reasons.

If Wrysk saw a specific post or project, a link would settle it. I did not invent one.

## 3. ECS and terrain: the common split

- **Both engines keep terrain out of the entity system.**
  - Minecraft: paletted sections. Veloren: Chonk resources in specs. Cubarium: a dense `VoxelWorld` resource. Our crate states the same reasoning: random access, and no archetype churn from millions of voxels.
- **Fine-grained static props go into the terrain record as small data.** Minecraft uses block states; Veloren uses sprites in 3 bytes, growth stage included.
- **Data-heavy fixtures** become side objects keyed by position: Minecraft's block entities.
- **Free movers and anything with an inventory or AI** are entities.
- **Change events are the glue.** Edits are collected, deduplicated and applied once per tick. One change record (Veloren's `TerrainChanges` with old/new diffs, Minecraft's block-update queue plus scheduled ticks) then drives the dependent systems: light, remesh, sprite support, paths and persistence.
- **Dirty state is tracked per chunk.** Remesh, save and network sync all run per chunk, never per world.
- **Where an ECS helps cubarium.** Colonists, jobs and claims, items and haul loads, stores and their stock ledgers, buildings and workstations, blueprints and designations.
  - These are heterogeneous objects with optional parts, queried by kind and position, created and destroyed often.
  - bevy_ecs already runs our schedule. `Changed<T>`, events and observers would give stores, claims and jobs the same change-driven updates the terrain gets from the edit log.
  - It also matches the plan for colonists to be real sim animals (roadmap SC5): one component set shared by colonists and wildlife, as Veloren shares components between players and NPCs.
- **Where it doesn't help.** Per-voxel terrain, water, pore water, sky and light fields. These stay dense or chunked arrays held as resources.
  - Moving plants and animals into the ECS is a separate choice. Their sorted stores work today, and moving them only pays off once colonists need to query them alongside other entities.

## Lessons for cubarium (ranked; options with costs, no picks)

1. **One per-tick terrain change record, grouped by chunk, read by every terrain-derived system.**
   - Today: `SolidLog` (edit_log.rs:24-61) records solidity flips only, and only the route graph reads it. Four systems still rebuild whole (roadmap:142, SC1).
   - Veloren's shape is `{modified_chunks, modified_blocks: old→new}`, applied at one point in the tick, plus a `skip_remesh`-style test per consumer.
   - Options:
     - (a) Extend `SolidLog` into a material-diff log with per-chunk revision counters. Small to medium; it fits the S1/§10 plan.
     - (b) A bevy `Events<TerrainEdit>` drained in a fixed phase. That is the same data, with the ECS taking care of ordering.
   - Cost: every consumer needs a local patch path, and the sky cache needs the cone rule from §10 (Veloren's TODO shows that a fixed radius is only an approximation).
   - Batching also matters. A colonist digging a 0.5 m block at 0.125 m cells is 64 `SetMaterial`s. Apply a designation's cells as one batch, so each consumer patches once and water displacement is solved once.
2. **Chunked storage before 512²** (SC3).
   - 32×32-column chunks match the pathfinding plan's chunk (pathfinding-plan §2), Veloren's Chonk and the GPU tiling idea.
   - Per-chunk `Arc`s give copy-on-write lends and snapshots: today's whole `material` copy (lend.rs, snapshot.rs per §10) becomes a copy of the touched chunks.
   - Compression options:
     - (a) Plain dense per-chunk arrays. Simplest; mostly helps locality and dirty tracking.
     - (b) Veloren-style homogeneous groups or below/above stripping. It saves the air and bedrock bulk and costs an index lookup per access.
     - (c) Minecraft palettes. Material has 4 values, so 2 bits, but every water rule's random access pays for unpacking.
   - The bigger memory item is **dense `free: Vec<f64>`**: 151 MB at 512²×72, against 19 MB of material. Per-chunk water that exists only in wet chunks, or f32, is where the space is. That ties into "sleeping water" (SC3).
   - The u128 column mask (world.rs:1090) caps height at 128 cells. That is fine at 72, but a deeper map at 0.125 m would need two words.
3. **Name the small objects' home before building them** (Minecraft's three-way split; Veloren sprites).
   - Walls, floors, ramps, ladders and doors: new `Material` kinds or a few state bits. The u8 has room. Paths, the solid bitmask and the renderer then see them for free.
   - Workstations, stores, beds: entities pinned to a cell (the block-entity pattern), plus a points-of-interest index per chunk updated from the change log. That makes "nearest free bed" or "nearest store holding X" a local lookup, which is SC5's "job search indexed by area".
   - Items: entities, or per-cell stock piles. Piles are cheaper at 100 colonists, and Minecraft merges item entities for this reason.
   - Cost: every new solid kind has to declare its water behaviour (porosity, displacement) under the closed budget, because SetMaterial's displacement rule (world.rs:75-80) applies to it.
4. **The dig-unit choice sets edit volume, log pressure and storage layout.**
   - **0.125 m single voxels:** the finest look, and 8× the edits of 0.25 m. A 4096-entry `SOLID_LOG_CAP` fills after 64 half-metre blocks dug between a reader's visits, so global rebuilds come sooner unless the log is per chunk.
   - **0.25 m aligned 2×2×2 blocks over 0.125 m storage** (the roadmap's recommendation, roadmap:362-363): 8× fewer edit commands, the same storage and look. Each dig still flips 8 cells, so the gain comes from batching (lesson 1), not from fewer cell writes.
     - Built materials could store at block granularity in a side layer, as Minecraft and Veloren treat the block as both storage unit and edit unit.
   - **0.5 m blocks:** 64 cells per dig. Coarse for 1 m colonists: a 1-block door gap is half their height. Fewest commands.
   - **Storing terrain at 0.25 m outright** (already the `default`/`wide` presets' `voxel_m`) cuts 512² memory and per-dig work 8×. It also changes drawn organism heights (roadmap:396 quotes heights in 0.125 m voxels) and conflicts with the "organism graphics keep resolution" direction. This is an art and scale call.
5. **Ecology everywhere: options, given that neither engine does it at full fidelity.**
   - Minecraft runs detail only in loaded chunks, though growth everywhere loaded uses random ticks. Veloren runs detail near players and rtsim, an abstract dual, everywhere.
   - Wrysk's rule ("the camera decides drawing only") rules out tying fidelity to the camera, but not tying it to **activity**.
   - Options:
     - (a) Full fidelity everywhere: cost grows linearly with area, about 4.3× today's floor at 512².
     - (b) Sleep quiescent chunks and wake them on events: water at rest, no animals, no edits. The camera plays no part. Cost: wake rules must be exact under the conserved water budget.
     - (c) Minecraft-style random ticks for slow processes such as groundcover spread, regrowth and seed-bank germination. Cost is proportional to chunks, and the rates come out the same in expectation. This is a mechanism change, not a fidelity drop.
     - (d) A Veloren-style abstract dual for far regions. This is a real fidelity change and would need Wrysk's explicit approval under his rule.
6. **Paths: keep the hierarchical plan, and borrow budgeted, incremental searches.**
   - Veloren and Minecraft both avoid global graph maintenance by doing per-agent bounded A* straight on blocks, with an iteration budget spread over ticks.
   - Cubarium's L0/L1/L2 plan (pathfinding-plan §0) is more ambitious and fits 100 colonists with shared fields better.
   - The cheap borrow is Veloren's `max_iters`-per-tick polling for long colonist trips, so a 512² route never spikes one tick.
7. **Saves as chunk diffs or chunk-coherent writes.**
   - Veloren saves only edited blocks per chunk, over regenerated terrain (terrain_persistence.rs:64, 235). Minecraft saves dirty chunks into region files.
   - Our save clones the whole world (roadmap:149 says the clone peaks at 512²).
   - Options: (a) per-chunk dirty saves of state chunks; (b) diffs over a regenerable seed. But water and soil state is not regenerable, so (b) covers terrain only.

Sources:
- Minecraft: minecraft.wiki/w/Chunk_format, minecraft.wiki/w/Tick, minecraft.wiki/w/Block_update, minecraft.wiki/w/Block_entity.
- Veloren: the source clone above; blog.jsbarretto.com/post/veloren (2026-09-15); book.veloren.net/introduction/what-is-veloren.html; gitlab.com/veloren/legacygame; veloren.net/devblog-207, devblog-211; gamingonlinux.com 2020-06 interview.
- Minecraft items marked "my knowledge" are from the decompiled-code literature and were not re-verified this session.
