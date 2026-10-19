---
design_status: proposal
last_reviewed: 2026-10-18
---

# PATHFINDING-PLAN: walking graphs for big maps and frequent terrain edits

A proposal, not a decision. It covers the outline Wrysk approved on 2026-10-18: chunked
graphs with local rebuilds, HPA\* on top, one shared annotated graph, coarse nodes for big
bodies, and canonical components first. Nothing was built or run for this plan.

- **Measured** numbers come from the ROUTE-GRAPH cost probe: `route_graph_cost` on 640·128·96
  and 256·72·24, saved under `scratchpad/cost/{wide2,out}/run/stdout.log`. Two more
  measured sources are REFLEX-COST (`.claude/ledgers/scale.md`) and fidelity-map §0.
- **"est."** marks my own arithmetic, with the reasoning given next to it.

Code references are to branch **`route-graph` at 32fe1d05** (worktree
`.claude/worktrees/route-graph`). That branch is **not on main yet**. Its labd test job
`1018-184500-route-graph-tests-1ce1` aborted because `cargo nextest` is missing on eidolon,
not because a test failed, and its timing jobs were cancelled. Paths are shortened: `fauna/`
means `crates/cubarium-voxel-fauna/src/`, and `sim/` means `crates/cubarium-voxel-sim/src/`.

---

## 0. Summary

| layer | what it is | exact? | rebuilt when |
|---|---|---|---|
| L0, face graph | Support faces and step, climb and line edges, kept in 32×32-column, full-height chunks. One shared node set; each lineage gets a validity bitmask per node and edge. | Yes. It is today's graph, order for order. | An edit's dirty box touches the chunk. |
| L1, chunk summary | For each lineage and chunk: local regions, border transitions (entrances), and exact distances between entrances inside the chunk. | Yes, inside the chunk. | L0 changes, or a wade flip lands in the chunk. |
| L2, abstract graph | For each lineage: entrances as nodes, and global components from a union-find over regions. | Components exact; distances near-optimal. | Any L1 change. Cost scales with the number of chunks, not faces. |

- **Local queries stay exact on L0** and cost the same at any map area. These are the
  reflexes, `node_under`, `island`, and bounded BFS fields.
- **Unbounded queries move to L2.** These are den fields, routes to the pack leader, and
  glider walks with no step limit. L2 searches entrances, then refines inside the chunks
  being walked.
- **Caches key on explicit versions** (per chunk, and per lineage's abstract graph) instead
  of `Arc::ptr_eq`.
- **A global rebuild stays as a fallback.** It runs when the edit log overflows or a batch
  dirties more than a quarter of the chunks.

---

## 1. Today's graph, precisely

### 1.1 Nodes

`RouteGraph::raw` (`fauna/encounter.rs:793`) keeps a face when all of these hold:

1. **Standable** (`standable_faces`, `encounter.rs:62`):
   - `is_support`: solid at `y`, void at `y+1` (`cubarium-voxel/src/world.rs:297`, a column
     bit mask);
   - water depth on it is at most the adult's wade depth (`RouteTerrain` passes ∞ and applies
     water separately);
   - `has_headroom`: `headroom_voxels = ceil(height / v)` void cells in its own column
     (`body.rs:4680`, `body.rs:308`).
2. **Inside the depth edges.** The disc's centre is at least `r` from z = 0 and from the
   depth edge (`encounter.rs:805-812`).
3. **Disc clear.** `pose_clear(view, centre, y, r + clearance, headroom, step)`
   (`body.rs:4011`) holds. The disc stands on the highest support face under it that is
   within its step up (`disc_ground_layer`). No solid may overlap the disc for `headroom`
   layers above that ground. Live walking uses `route_clearance_m` 0.0 and line clearance
   0.03 m (`lib.rs:2808-2809`). Founding and habitat use `clearance_margin_m` 0.03 for both
   (`knobs.rs:724`, `RouteGraph::for_founder`).

**Order and index.** Nodes are ordered **(y, x, z)**, which is the loop order of
`standable_faces`. The index is an `FxHashMap<Site, usize>`, shared through an `Arc` between
a lineage's terrain graph and the graph derived from it (`NodeIndex`, `encounter.rs:536-550`).

### 1.2 Edges (`encounter.rs:821-885`; CSR since ROUTE-GRAPH)

- **Step edges.** For each node, look at the +x neighbour (which wraps at the ring seam) and
  the +z neighbour (which stops at the depth edge). An edge joins any node in that column
  whose layer is within `climb = step.mutual() = min(up, down)`. The disc must be clear at
  the midpoint on both layers. Each edge is pushed in both directions.
- **Tight edges.** When the line disc (the disc plus the line margin) does not clear, the
  edge stays only if `motor_walk` (`body.rs:3959`) walks it both ways (SP-STUCK). That walk
  sweeps the disc in sub-steps of a quarter voxel and reads water along the way.
- **Line edges** (`lines`). These are the subset of edges where both nodes and the midpoint
  clear the wider line disc. `walk_line` and `pursue` read only these.
- **Climb edges.** For lineages with `climbs_walls`, `wall_ascent(dir)` (`body.rs:4183`)
  links a wall's foot to its top in the neighbouring column. The top can be any height
  above the foot. The rule reads the whole wall height in both columns.
- **What is not an edge.** Jumps are not edges. DROP and the jump into water are off-graph
  searches in the reflex (`drop_way*`, `encounter.rs:1412-1460`). Glides are off-graph too.
- **Ring wrap.** x wraps through `rem_euclid(width)`; z does not wrap.

**Order of each adjacency row.** A row is built in push order. Step entries come first, in
the order their pushing node is processed, and within one node as (+x, then +z) × ascending
neighbour layer. Climb entries follow, in node order × directions (+x, −x, +z, −z). That
order can be rebuilt from Sites alone (§8.2), which is what lets a chunked build come out
order-identical.

### 1.3 Components, sizes and extents (`from_raw`, `encounter.rs:900-937`)

- **Component id.** A DFS in node order gives each component the **index of its first
  node**, which is its lowest index and so the lowest (y, x, z) face.
- **Extents.** Each component gets an extent: the unwrapped x span along the DFS, and
  `max − min` in z. `island()` reads them (`encounter.rs:1064`) only when `2·side ≤ width`.
  Wider squares use `island_walk`.
- **Canonical except for wide components.** Each edge moves at most one column in x, so the
  unwrapped x values form a contiguous run of component columns. For a component whose
  minimal covering arc is shorter than w/2, that run is exactly the arc. So **those extents
  are already canonical.** Only components spanning half the ring or more give values that
  depend on walk order. `island()` never distinguishes those values: any of them is at least
  `side`, so it returns false either way. They still make `differs_from` sensitive to build
  order.

### 1.4 Water

- **Live graph = terrain graph minus deep nodes.** The live graph is the terrain graph less
  the nodes under water deeper than the adult wades (`RouteTerrain::graph`,
  `encounter.rs:730`).
- **One shared water read per tick.** `RouteWater::read` (`encounter.rs:630`) scans **every
  support face** each tick. That is O(area), about 65k faces on wide.
- **A flip triggers an O(N) re-derive.** A remapped CSR is built over the whole graph, and
  the previous graph comes back when a flip toggles back (`Fauna::routes`, `lib.rs:5105`).
- **Fields expire with the graph.** Each re-derive makes a new `Arc` and so drops every
  route field keyed on the old one.

### 1.5 Parameters per lineage (adult, `v` = 0.125 m)

Sources: `body.rs:2312-3230` placeholders, and the cost probe for node counts and wade depths.

| lineage | r (m) | headroom (vox) | step up/down → mutual | wade (m) | walls | nodes on wide (terrain / live) | build (ms) |
|---|---|---|---|---|---|---|---|
| littershredder | 0.0625 | 1 | 2/2 → 2 | 0.031 | yes | 65,113 / 54,861 | 78 |
| frondgrazer | 0.1875 | 3 | 3/3 → 3 | 0.188 | no | 59,341 / 50,059 | 107 |
| lanternjaw | 0.125 | 4 | 3/3 → 3 | 0.225 | no | 59,174 / 49,913 | 73 |
| capgnawer | 0.105 | 2 | 2/2 → 2 | 0.048 | yes | 58,527 / 48,700 | 82 |
| loftstrider | 1.1 | 28 | 9/9 → 9 | 0.85 | no | 36,215 / 33,600 | **1,114** |
| ripple-snail | 0.095 | 1 | shredder's (`..shredder`) | ∞ (aquatic) | shredder's | 58,543 / 58,543 | 87 |
| bellwing (ground) | 0.0625 | 1 | 0/0 → 0 | 0.016 | no | 65,113 / 54,590 | 47 |
| seedporter | 0.125 | 2 | 2/2 → 2 | 0.100 | no | 58,527 / 48,811 | 74 |
| Veilhound | 0.175 | 5 | 4/4 → 4 | 0.300 | no | 59,725 / 51,307 | 104 |

- **Wide totals:** about 65k support faces (1.06 per column), and **1.77 s** to build all nine
  graphs from scratch on one thread. On 256·72·24 the total is about 0.08 s.
- **Loftstrider cost:** its build is about 33 µs per node, against 1.2–1.8 µs for the others.
  Each `pose_clear` scans about 19×19 columns × 28 layers.
- **Wade flips on wide:** a re-derive costs 1.8–4.5 ms per flip. In the probe's dry phase the
  seedporter flipped on 664 of 1200 ticks, and 268 of those flips returned to the previous
  graph. A check costs 0.2–1.1 ms per lineage per tick.

### 1.6 Consumers and the queries they make

Notation for the query column:

- **B(k):** BFS distances bounded to k steps.
- **B(∞):** BFS over the whole component.
- **A\***: `path()`.
- **C:** component id or size.
- **E:** extent / `island`.
- **L:** line test.
- **N:** local node lookup (`node_near` / `node_under`).
- **S:** a scan of every face.

| consumer (file:line) | query | bound | needs exact? |
|---|---|---|---|
| Lanternjaw flower ambush `flower_ambush` → `route_from` (`hunt.rs:1065`, `:575-594`) | N, B(reach) | `reach_steps` = cruise × `patrol_give_up_s` (60 s) / v | yes (bounded) |
| Hunter patch choice / meal / catch foray (`hunt.rs:349,664,1257` via `route_from`) | N, B(reach), field keys | same | yes |
| Hunter travel waypoint (`hunt.rs:597, 817`; `Fauna::hunt_path` `lib.rs:5209`) | L, B(reach) from goal, `next_toward` | same | yes |
| Pack target choice `choose` (`pack.rs:1601`, `:1666`) | N, B(reach), strike node in field | cruise × `chase_give_up_s` 20 × `route_reach_fraction` 0.8 / v | yes |
| Pack `route_step`, `level_step` (`pack.rs:1104, 1015`) via `pack_path` (`lib.rs:5268`) | L, B(reach), `pursue` | reach | yes |
| Pack `draw_step` (`pack.rs:1356`, `:1425`) | C, **B(∞) from leader**, nearest goal | none | distance ranking |
| Pack `follow_step` (`pack.rs:1448`, `:1463`) | L, **B(∞) to leader** | none | route |
| Den homing `must_walk_home` / `way_home` (`pack.rs:489, 1831`) via `den_path` (`lib.rs:5289`) | N, way_on_path, **B(∞) from den**, step count vs reserve | none | threshold |
| `den_way` sense (`pack.rs:452`), `warm_den_paths` (`pack.rs:475`) | membership in B(∞) = **same component** | none | yes (C suffices) |
| `renew_dens` (`pack.rs:676`) | C, **S** (all faces within `den_search_m` 8 m) | spatial 64 cols | yes |
| `litter_den` (`pack.rs:754`; cadence `route_refresh_s` 60 s at `:772`), `litter_walks_home` (`:803`) | **S** (faces within 4 m of pups), **B(∞) with pup-wade mask** | none | yes / reachability |
| Veilhound tactics `walk_to`, `reachable`, `options` (`tactics.rs:1558, 2095, 2394`) | N, L, B(reach) | reach | yes |
| Pack `close_in`, `out_of_pit` (`pack.rs:936, 1766`) | L, way_on | `pit_search_m` 4 m | yes |
| Glider `roost_target` (`glider.rs:1760`) | N, C | — | yes |
| Glider `walk_target` (`glider.rs:2758`, `:2818`) | N(under), C, L, **A\* (max_steps may be ∞)** | budget-derived | route |
| Glider/step `off_graph_exit` (`glider.rs:2692`) | N(under), E, way_on | `way_on_m` | yes |
| Jump reflex, trapped re-read (`jump.rs:172`, re-read cadence `route_refresh_s` at `:209-222`, DROP `:232-244`) | off_graph_exit, drop_way(_into) | `way_on_m`, reach | yes |
| Wade reflex (`jump.rs:378`, `:422-520`), `water_way_out` (`:536`) | wade_pocket, C size (`component_len`), wade_way | `shallows_search_m` | yes |
| Vigil `route_away` (`vigil.rs:935`) | N, neighbours | local | yes |
| Shallows `shallows_target` (`step.rs:7339`) | N, way_on | reach | yes |
| Founding / habitat (`sim/habitat.rs:1270, 1433-1445, 1744-1775, 1833-1872, 2259`; `founding_faces` `encounter.rs:1986`) | full build on the founding margin, C, sizes, E (`island`), B(1), S | global, one-off | yes |
| RouteMap (column rule, not the disc graph) (`habitat.rs:1237, 1813, 2366, 2778`; `cubarium-search` `commands.rs:1940`, `landscape.rs:175`) | `route_components` | global, one-off | out of scope |

Two observations shape the rest of the plan:

1. **Most queries are local or bounded, and only a few grow with the map.** Bounded B(k)
   costs scale with k² (reach radii of about 100–150 steps, est.), not with map area. The
   costs that do grow with area are:
   - full builds;
   - O(N) wade re-derives;
   - the O(area) water scan each tick;
   - B(∞) fields: den, leader, litter;
   - S scans: dens, litter;
   - an unbounded glider A\*.
2. **Flips throw away the whole-graph fields.** Every flip anywhere on the map makes a new
   `Arc`. That drops every den and pack field, which then cost an O(N) B(∞) to rebuild.
   - Flips get more frequent as the wet area grows, and each re-derive costs more as N
     grows. So this term grows roughly with area² (est.).

---

## 2. Chunk scheme

**Size: 32 × 32 columns, full height.** Edge chunks are partial when W or D is not a multiple
of 32.

| consideration | 16 | **32** | 64 |
|---|---|---|---|
| faces per chunk (1.06/col) | ~270 | **~1.1k** | ~4.3k |
| loftstrider disc (≈18 cols wide) | spans 2–3 chunks; entrances fragment | **fits in one** | fits |
| dirty box of one dug voxel (small bodies 7×7, LS 23×23, §3) | 1–4 / 4–9 chunks | **1–4 / 1–4** | 1–4 / 1–4, at 4× the cost |
| hunter reach (~130 steps, est.) | ~8 chunks | **~4 chunks** | ~2 chunks |
| chunks: terrarium 256×48 / wide 640×96 / 512² | 48 / 240 / 1024 | **16 / 60 / 256** | 4 / 10 / 64 |
| abstract graph per lineage at 512² (est. 4–8 entrances per chunk) | ~6k nodes | **~1.5k** | ~400, but too coarse on small maps |

At 32, a chunk is 4 m: about 1.8 loftstrider widths and 9–20 small-body lengths. It keeps an
edit's rebuild near 1k faces, and keeps the abstract graph small enough to search in well
under a millisecond (est.).

**Vertical layers.**
- **No vertical chunking.** Nodes are support faces, about one per column, so a full-height
  chunk is still only about 1k nodes. Splitting by height would add portals for climbs and
  steps and save nothing.
- **Caves, ledges, roofs and climbable walls are separate regions** (connected components)
  inside the chunk. Entrances belong to regions, so a cave floor and the roof above it never
  share an abstract node.

**Ring wrap.**
- The chunk x index is taken mod `ceil(W / 32)`. The last chunk's east border is the seam to
  chunk 0.
- If W is not a multiple of 32, that last chunk is narrower. The seam is still an ordinary
  border.
- Depth edges have no neighbour.
- Abstract heuristics use the wrapped x distance, as `path()` does today.

**Border edges.**
- Every L0 edge joins neighbouring columns, so an edge crossing a chunk border has its two
  ends in adjacent border columns.
- Each chunk stores its own rows. A row entry is a `NodeId = (chunk: u16, local: u16)`, so
  entries can point into the neighbouring chunk.
- A cross-border edge is stored once in each chunk's rows, one per direction.
- Rebuilding chunk A also rewrites the mirror entries in neighbour B's border rows. That
  patch touches only B's border columns and bumps B's version.

**Climbs and jumps across chunks.**
- A climb moves one column horizontally at any height difference, so it is an ordinary
  border edge.
- The wall rule reads the whole wall height in two columns. Its dirty footprint is therefore
  "these columns, every layer" (§3).
- Jumps (DROP, the water jump) are not edges. They stay off-graph local searches over the
  world, bounded by `way_on_m` and reach, and look up nodes through the chunk facade. They
  cross borders freely.
- If a future leap (the Veilhound's rear-and-jump) becomes a graph edge spanning J columns,
  the dirty radius grows by J and the edge is stored like a border edge. No other change.

**Alignment with storage tiles (Astra §2.1). My call: align, but do not depend on them.**
- Graph chunks are defined in column space: origin 0, size 32.
- When storage tiles land, a horizontal tile size that divides 32 makes one tile revision
  map to one graph chunk.
- The graph reads the **edit log** (§3), not tile revisions, so it works today, before tiles
  exist.
- Ecological patches (Astra §2.1) are a different object. The graph's per-chunk regions are
  connected pieces of a support surface, though, so they could seed patches later.

---

## 3. Local invalidation

### 3.1 The edit log (cubarium-voxel)

- **Two terrain write paths exist today:** `Command::SetMaterial` (`cubarium-voxel/src/water.rs:2356-2367`)
  and `repair_isolated` (`generate.rs:1702`). Both bump the world-wide `terrain_version`.
- **Add a `solid_version` and a bounded log.** The world keeps a `solid_version` (u64) and a
  ring of up to about 4,096 changed cell indices, recording only changes that flip
  solidity. The route graph reads only solidity (`is_solid` / `is_support`), so a soil ↔ rock
  change does not invalidate routes.
- **The route graph keys on `(world id, solid_version)`** instead of
  `terrain_cache_key()`'s `terrain_version`.
- **Overflow means global.** If the ring has lost entries since the graph's version, the
  graph runs the global fallback (§3.5).

### 3.2 What a changed cell dirties

Let the changed cell be e = (ex, ey, ez). Let `R_L = ceil((r_L + max(clearance, line clearance)) / v) + 1`:
3 for the small bodies and **10 for the loftstrider**.

- **Node and edge tests for lineage L** read:
  - cells within the disc around face and midpoint centres, plus the motor walk's swept disc
    along tight edges;
  - layers from the face up to `y + step.up + headroom`.

  The **dirty face set** for L is therefore every face with:
  - its column within `R_L` (wrapped) of (ex, ez), and
  - `ey − step.up − headroom − 1 ≤ y ≤ ey + 1`.

  The `+1` covers the support bit of the face itself and of the face just above.
- **Climbers** also dirty every face, at any layer, in column (ex, ez) and its four
  neighbours, because the wall rule reads the whole wall height.
- **Rebuilt edges:** every edge with at least one end in the dirty set, plus the mirror
  entries. An edge between two clean faces reads no cell within `R_L` of e (both its
  midpoint disc and its swept disc fit inside that radius), so it cannot change.
- **The shared dirty box** for the shared graph is the union over lineages. In practice
  that is a 23×23-column box (the loftstrider's) around the edit.

**Proposed granularity: rebuild whole chunks that intersect the box.** Splicing in only the
faces inside the box would be cheaper for the loftstrider (§4.5). It is left as an
optimisation for after measurement, because a whole-chunk rebuild is simpler to make exact.

### 3.3 Wade flips

- **Water never changes L0.** A flip for lineage L sets one bit in that lineage's wet mask
  in the chunk. Traversals skip masked nodes, which is what `RouteTerrain::graph` does today
  by remapping.
- **The tight-edge motor walk** reads water only on its two end faces, and only past the wade
  depth (ROUTE-GRAPH's proof, `encounter.rs:134-141`). So masking nodes is exact.
- **Flipped chunks recompute L1** for L, with no CSR remap and no `Arc` for the whole graph.
- **The water read becomes event-driven.** Instead of scanning every support face each tick,
  read the world's wet set: only faces whose cell over them holds free water, or held it at
  the last read.
- **Dependency:** the ledger's open item. The `LaggedWorld` read copy never updates the wet
  set (`lend.rs`), and `view.wet_cells()` on the fauna view may be stale. That must be fixed
  first, or the per-tick read stays a full scan. The full scan is still correct, only O(area).

### 3.4 Propagation

1. **L0 rebuild** for each dirty chunk (§3.2). If the result equals the old chunk, the chunk
   version is kept. This is the chunk-level form of ROUTE-GRAPH's "keep the `Arc` if nothing
   changed".
2. **L1 rebuild** for each changed chunk, per lineage (regions, entrances, intra-chunk
   distances), and also for chunks where a flip landed.
3. **L2** for each lineage whose L1 entrance set or distances changed:
   - re-run the union-find over regions for global components, sizes and canonical extents.
     That costs O(regions), not O(faces), and a full recompute is cheap enough that splits
     need no decremental structure;
   - bump that lineage's abstract version.
4. **Caches** (§3.6).

### 3.5 Global fallback

A full rebuild runs on any of these:

- the edit log overflowed;
- a batch dirties more than 25 % of the chunks;
- the world identity changed (load, swap);
- the first read.

Chunks are independent and deterministic, so the rebuild runs in parallel per chunk and is
published as one new epoch. My call: **synchronous**. A stale graph read for several ticks
would break the guarantee that the graph matches the world.

### 3.6 Versioning, so a cache is never stale

- **Snapshots are immutable.** A lineage's graph is an `Arc<Epoch>` holding `Arc<Chunk>` per
  chunk plus that lineage's L2.
- **An update builds a new epoch** that shares the unchanged chunk `Arc`s. Nothing is
  mutated behind a shared `Arc`.
- **Each chunk carries `(chunk id, version: u64)`.** Versions come from one per-world
  counter that only increases. Each lineage's L2 carries `abstract_version`.
- **Cache keys** (replacing `Arc::ptr_eq` on `pack_paths`, `den_paths`, `hunt_paths`,
  `lib.rs:4489-4501`):

  | cache | valid while |
  |---|---|
  | bounded field (hunter, pack reach) | every (chunk, version) its BFS touched is unchanged; the field stores that list, about 4–16 entries |
  | abstract field (den, leader) | `abstract_version` unchanged, plus the chunk version of the endpoint being refined |
  | component reading | `abstract_version` |

- **Reads inside a tick see one epoch.** Updates apply at one deterministic point: the first
  `routes()` call of the tick, as today, consuming the log up to the view's `solid_version`.

---

## 4. Hierarchy

### 4.1 L1 per chunk and lineage

- **Regions:** components of the chunk's valid, unmasked nodes over in-chunk edges.
- **Transitions:** for each border side, the cross-border edges that are valid for the
  lineage, grouped into maximal runs. Consecutive edges belong to the same run when their
  ends are joined by edges on both sides.
  - Each run gets one entrance pair at its middle.
  - Runs longer than 8 get a pair at each end instead, following HPA\*'s long-entrance rule.
    That caps how far a route has to detour to reach an entrance.
- **Intra-chunk distances:** BFS from each entrance node inside the chunk, using only the
  chunk's own nodes. The table is E² u16 entries, about 12² per chunk (est.).

### 4.2 L2 per lineage

- **Abstract graph:** entrances as nodes; intra-chunk distances as edges inside a chunk;
  cost-1 edges across a border.
- **Global components:** a union-find over regions. Border edges join regions, and so do
  intra-chunk links, since a region lies inside one chunk.
- **Component sizes** are sums over regions.
- **Canonical extents:**
  - x: the minimal covering arc of the union of the regions' column sets (a W-bit set per
    component), found from the largest gap;
  - z: `max − min`;
  - x is stored as `WIDE` when it is at least w/2.

  Together these give exactly today's value wherever `island()` reads one (§1.3, §7).

### 4.3 Queries

- **Local and bounded queries stay exact on L0** through the chunk facade: `node_near`,
  `node_under`, `island`, `way_on*`, `drop_way*`, `wade_*`, `walk_line*`, `pursue`, B(k),
  and `path()` with a finite bound.
  - Costs depend on query radius, not map area.
  - Distances move to dense per-query arrays (generation-stamped `Vec<u32>` over the visited
    chunks) instead of `FxHashMap`.
  - "Is goal within k?" queries (`reachable`, strike-node-in-field) can use a bounded A\*
    with the wrapped-Manhattan bound instead of a full B(k) field. Same answer, much less
    explored.
- **Unbounded queries go through L2:**
  - **Point to point** (glider walk with infinite steps, follow the leader):
    1. Insert the start and goal into their chunks' entrances with in-chunk BFS.
    2. Run abstract A\* with the wrapped-Manhattan bound, which is admissible because each
       step moves at most one column.
    3. If the ends are within 2 chunks of each other, skip L2 and run an exact local A\*.
  - **Field from a goal** (den, leader):
    1. Run an abstract Dijkstra from the goal's entrances, caching `D_abs(entrance)` per
       pack, keyed on `abstract_version`.
    2. Answer a member at node f with `min_e d_local(f, e) + D_abs(e)` over the entrances of
       f's region, where `d_local` is one in-chunk BFS cached on that chunk's version.
    3. `next_toward` along the field is the refinement step: inside f's chunk, the neighbour
       with a smaller local-plus-abstract value.
  - **Membership** (`den_way`, `warm_den_paths`): "the field contains f" is exactly "same
    component". It becomes a component comparison, which is exact.
  - **Scans** (`renew_dens`, `litter_den`): iterate the chunks within the search radius
    (64 or 32 columns). Gather faces and sort them by canonical key, so the order matches
    today's `graph.faces` order.

### 4.4 Refinement while walking, and re-planning on edits

- **Lazy refinement.** A walker holds an entrance plan tagged with `abstract_version`. Only
  the current chunk's leg is refined: an exact in-chunk A\* to the next entrance, optionally
  through the next chunk to round corners. Existing `pursue` / `walk_line` smoothing then
  steers along line edges as it does today.
- **Re-planning.** When `abstract_version` changes, a walker re-plans from where it stands
  only if a chunk on its remaining plan changed version. Otherwise it keeps the plan. A
  current-chunk version change re-refines the leg.
- **Breaches.** A breach that merges two components shows up as a component change, so a
  walker that had "no route" re-reads at its next sample.

### 4.5 Expected costs (est. unless marked measured)

Assumptions for 512²: about 280k support faces (wide's 1.06 per column × 262k columns,
assuming similar terrain), and costs scaling linearly from the wide measurements.

| item | wide today (branch) | 512² today (est.) | 512² with this plan (est.) |
|---|---|---|---|
| full build, all 9 lineages, 1 thread | **1.77 s measured** | ~7.5 s | ~2–2.5 s for one shared pass with prefilter (§5), ÷ threads; only as fallback |
| dig one voxel | full rebuild = 1.77 s | **~7.5 s stall** | 1–4 chunks × (~2 µs × 1.1k faces × 8 small lineages ≈ 18 ms) + LS (~0.6k faces × 33 µs ≈ 20 ms per chunk, ~2 ms with prefilter) → **~5–40 ms**, flat in area |
| wade flip | 1.8–4.5 ms re-derive **measured** | ~8–19 ms per flip per lineage | L1 recompute of one chunk ≈ 0.1–0.3 ms, flat |
| per-tick water check | 0.2–1.1 ms per lineage **measured** | ~1–4.5 ms per lineage | O(wet faces) once the wet set is reliable |
| den field (whole-component BFS, FxHashMap) | ~50k nodes, rebuilt after every flip | ~280k nodes, ~25–40 ms, rebuilt after every flip | abstract Dijkstra ~0.1–0.3 ms per abstract change + ~0.05 ms per member |
| lanternjaw bounded BFS | ~50k nodes per call, ≈ 20 % of 14 ms reflex **measured** | ≤ ~2× wide's (the reach diamond is no longer clipped by the 96-deep band) | same count, ~3–5× faster on dense arrays + cached on chunk versions; REFLEX-FIX already makes it lazy |
| memory (graph state) | ~3 copies × ~100 B/node × 9 lineages | ~0.3–0.7 GB | ~40 B/face shared + small L1/L2 ≈ **15–30 MB** |

Reasoning for the memory row:
- **Today:** each lineage holds `RawGraph` (faces 12 B; `usize` CSR about 40 B; index map
  about 30 B per entry shared), the derived graph (another CSR, components, maps), and the
  `prev` graph.
- **Plan:** a packed face (4 B), a u16 mask per lineage set (2 B), about 4 edge entries of
  (u32 id + u16 edge mask + u16 line mask), and column offsets.

---

## 5. One shared annotated graph

- **Shared work:**
  - enumerating support faces;
  - the column table for faces, replacing nine `FxHashMap<Site, usize>`;
  - candidate edges between faces in neighbouring columns within the largest mutual step
    (9, the loftstrider's), plus climb candidates;
  - the wet read.
- **Per-lineage annotation:**
  - `node_mask: u16`, bit L meaning the disc of L stands clear;
  - `edge_mask` and `line_mask` per candidate edge;
  - climb edges carry the bits of the climbers only.
- **Wade depth stays a separate per-lineage mask** (§3.3), because it changes on the water's
  timescale.

**What differs between lineages today, and how annotation covers it:**

| difference | covered by |
|---|---|
| disc radius, headroom, step (via `disc_ground_layer`) | node and edge bits, one exact `pose_clear` per lineage |
| mutual step (0–9) | edge bits; candidates enumerated to the largest step |
| tight-edge motor walk (needs radius, wade, step) | edge bits; computed per lineage as today |
| wall climbing (shredder, capgnawer, snail) | climb edges with climber bits |
| wade depth | per-lineage wet mask |
| aquatic snail (∞ wade) | wet mask never set |
| bellwing ground graph (step 0) | edge bits (no layer change) |
| gliders' ground legs (seedporter) | ordinary seedporter bits; glides stay off-graph |
| founding margin 0.03 (`for_founder`) | a separate annotated build with founding clearances; global and one-off, made by the same builder |

**Why bits and not a continuous clearance value (true HAA\*).**
- There are nine fixed lineages. Clearance here depends jointly on radius, headroom and step,
  because the ground layer under the disc depends on the step. Bits are exact and simpler.
- **A continuous per-face "largest clear radius" for each (headroom, step) class** is a
  possible later addition. It would let juveniles route on their own size, which is a
  behaviour change and is not proposed here.

**Speed-up that stays exact: a fast accept before `pose_clear`.**
- `pose_clear` only looks at solid cells in the layer band `[y+1, y+step.up+headroom]`
  within r.
- Keep a per-layer-band 2D distance-to-nearest-solid field, per chunk.
- If the nearest solid in the band is farther than r, the disc is clear and no scan is
  needed. Otherwise run the exact test.
- This removes most of the loftstrider's 19×19×28 scans on open ground. Its 33 µs per node
  should fall toward the small bodies' cost (est., to be measured in slice S9).

**Memory:** see §4.5. Shared storage stays in the tens of MB at 512².

---

## 6. Coarse nodes for big bodies

The loftstrider's disc spans about 18 columns. Supernodes of 2×2 or 4×4 faces would cut its
node count by 4–16× and quantise its routes to 0.25–0.5 m.

**How they would interact with §3–5.**
- They would be a lineage-specific L0′ layer, built from the fine L0 bits: a supernode is
  valid when the fine node at its block centre is valid.
- L1 and L2 would sit on L0′ for the loftstrider.
- The dirty box maps to blocks.
- The fine L0 stays for local reflex queries (`node_under`, `way_on`, DROP).

**Recommendation: defer until slice S9 is measured.**
- The loftstrider's large-map cost is its **build** (pose_clear), which the exact prefilter
  (§5) attacks without changing behaviour.
- Its routing consumers are reflexes and vigil (local); it is neither a hunter nor a pack
  animal.
- HPA\* already bounds long queries.
- Coarse nodes would change loftstrider route geometry, so they are a behaviour change
  (§8.3).

This is listed as decision D2.

---

## 7. Prerequisite: canonical components and extents

This is slice S0, done on today's monolithic graph and checked by `differs_from`.

1. **Extents.** Store the x extent as the minimal covering arc of the component's columns,
   and as `WIDE` (≥ w/2) when it is at least w/2. Store z as `max − min`.
   - This equals today's value for every component narrower than half the ring (§1.3).
   - `island()` returns the same for every input: wide components gave false before and
     still do.
   - Zero behaviour change. `differs_from` compares the canonical form.
2. **Component ids.** Make the id the **canonical key of the component's lowest (y, x, z)
   face**, an opaque `ComponentId`.
   - Today's id is the index of that same face, so every comparison by component is
     unchanged.
   - Audit for numeric use of ids:
     - `habitat::place` keys a `BTreeMap` by id, so the order changes only if ids are
       reordered. A packed (y, x, z) key orders exactly like today's index.
     - `renew_dens` ranks components by count, with ties broken by encounter order.
     - Food maps keyed by component are only looked up.
3. **Tie-breaks by canonical key, not node index.** Five places pick by index today:
   - `next_toward` (min (dj, j));
   - `node_near_where` (j < bj);
   - the `path()` heap (index in the tuple);
   - the hunter's explore pick (`far.sort_unstable()` over indices, `hunt.rs:517-525`);
   - `renew_dens` (`.then(a.cmp(b))` over enumerate indices).

   Index order *is* (y, x, z) key order today, so switching to the key is a **no-op now**.
   It makes those choices survive chunked numbering.
4. **Row order defined by Sites** (§8.2): document and assert the push-order key, so that a
   chunked build can reproduce it.

---

## 8. Behaviour preservation

### 8.1 Must be identical to a fresh full build

Equivalence is tested against the monolithic `walking_graph` / `for_founder`, extending
`route_graph_tests.rs`. These must match:

- **Graph contents:**
  - the node set;
  - the edge set and **row order**;
  - line edges;
  - the component partition;
  - sizes;
  - canonical extents;
  - the per-lineage wet masks against `standable_faces`.
- **Local reads:**
  - `node_near`, `node_under` and `island`;
  - `way_on`, `way_on_path`, `drop_way(_into)`, `wade_way` and `wade_pocket`;
  - `walk_line(_to)` and `pursue` (given the same field);
  - bounded `distances` (as maps);
  - `path()` with a finite bound, and `next_toward`.
- **Global and one-off reads:**
  - `founding_faces`;
  - the habitat verdicts;
  - `renew_dens` / `litter_den` picks;
  - `den_way`.

### 8.2 Row order

A chunked build can reproduce today's rows exactly. Each entry in row i is pushed while
processing one node p, at a known loop position. The sort key is:

- **step edges:** (key(p), dir ∈ {+x, +z}, layer of the far end), where p is whichever end
  had the other as its +x or +z neighbour;
- **climb edges:** a second band, sorted by (key(i), dir order (+x, −x, +z, −z)).

All of it comes from Sites, so per-chunk rows sorted by this key are identical to today's.
That matters for `line_end`, which follows the first adjacent node in a column when two
layers qualify, and for `next_toward`. My call: reproduce it. It is cheap, and it lets
"no behaviour change" be shown with an equality test instead of argued.

### 8.3 Near-optimal (HPA\*) answers: behaviour changes for the ecology and training threads

1. **Den homing.** `must_walk_home` compares route metres against reserve, and `way_home`
   follows the field.
   - Distances become `d_local + D_abs`.
   - Error comes only from crossing borders at entrance points.
     - **Worst case:** about half the run spacing per crossing (≤ 4 steps per crossing with
       the 8-run rule), i.e. ≤ ~12 % on a diagonal that crosses a border every 32 steps.
     - **Typical:** Botea, Müller & Schaeffer (2004) report HPA\* paths within about 1 % of
       optimal after smoothing.
   - **Mitigation:** for the step count only, refine with a **corridor A\***, an exact A\*
     restricted to the chunks of the abstract path and their neighbours. That gives the
     exact optimum unless the true shortest path leaves the corridor.
   - **Visible effect:** a hound decides to go home a few steps earlier near the reserve
     threshold. Home routes are equal in length but may break ties differently.
2. **Pack `draw_step` and `follow_step`** (B(∞) from or to the leader). The ranking of
   sensed goals by route distance can change only when two goals' route distances are within
   the HPA\* error. Route shape changes only in tie-breaks. Alternative: a Dijkstra bounded
   to the furthest sensed goal (exact, cost ∝ sensing radius²). **My call: use the bounded
   exact search for `draw_step`, since sensing is bounded, and HPA\* for `follow_step` only
   past 2 chunks.**
3. **`litter_walks_home`.** Becomes an A\* from the den to the nearest pup on the mask of
   faces a pup wades. That is exact for reachability. Only the cost changes.
4. **Glider `walk_target` with infinite steps.** HPA\* beyond 2 chunks: same reachability,
   route near-optimal.
5. **Optional, separate slice: event-driven re-reads.**
   - The trapped re-read (`jump.rs:209-222`) and the litter-den cadence (`pack.rs:772`) run
     on 60 s timers today.
   - Keying them on "a chunk within reach changed version" would make animals react to a dig
     at once and cost nothing while terrain is still.
   - That is a behaviour change (decision D3).
6. **Coarse loftstrider nodes, if done:** route geometry quantised to 0.25–0.5 m.

**Measurements for the A/B** (in the ecology thread's usual short-check form, 8 seeds × 2 h):
- Veilhound den returns;
- homing distance at departure;
- hunt success;
- pack cohesion (distance to leader).

---

## 9. Slices in order

**Rules for every slice:**
- **One deterministic check that fails loudly**, plus a cost readout.
- **Tests come from a separate opus-high authoring pass**, written against the assertions
  listed here, never by the implementer. No tuned numbers or world hashes are pinned. The
  checks are equalities against a fresh build and counts of what changed (memory:
  tests-never-pin-numbers, no-pinned-world-hashes).
- **Runs go through `lab submit`.** Workers never wait on them.

**S0. Canonical form, on today's graph** (after ROUTE-GRAPH merges). §7, items 1–4.
- *Check:* `differs_from` is order-sensitive and compares canonical extents. Builds of the
  same world from permuted processing orders give identical canonical graphs. Every consumer
  tie-break gives the same answer before and after, on the existing seeded fixtures. Assert
  equality of outputs over random probe points.
- *Cost:* none expected. Report the build-time delta.

**S1. Edit log and `solid_version`** (cubarium-voxel).
- *Check:*
  - every solidity flip from `SetMaterial` and `repair_isolated` appears in the log;
  - a material change that keeps solidity does not bump `solid_version`;
  - overflow is reported;
  - the route key moves exactly when solidity moves.
- *Cost:* bytes per entry; no tick cost.

**S2. Chunked shared L0, built whole, behind today's `RouteGraph` API.** Nine lineages in one
pass with bitmasks, and the column table in place of the hash index.
- *Check:* per lineage, node set, row-ordered edges, lines, components, sizes and canonical
  extents equal the monolithic build. Run on terrarium, d72 and wide presets, plus fixtures
  with:
  - caves under roofs;
  - climber walls;
  - the seam (W not a multiple of 32);
  - partial depth chunks.
- *Cost:* full-build time for all lineages against the summed per-lineage builds (measured
  baseline 1.77 s on wide); memory against today's.

**S3. Local rebuild on edits.**
- *Check:* random edit sequences, comparing against a fresh build after **every** edit:
  - dig and fill;
  - carve a tunnel through a ridge;
  - breach a wall between two basins, which merges components;
  - raise a wall, which splits them;
  - edits on chunk corners, on the seam, and next to climbable walls.
- *Edit-latency probe* (a `lab submit` job, reported, not asserted): dig one voxel and breach
  a 1×N wall on maps of 256×48, 640×96, 512×512 and 1024×1024 if memory allows. Report the
  per-edit ms per lineage and in total. Expect it flat in area.

**S4. Local wade flips and event-driven water read.**
- Prerequisite: the wet-set staleness fix. It is a separate package owned by the water thread.
- *Check:* the ROUTE-GRAPH water sequence (fill a pond, shower, dig a drain), comparing
  against a fresh build at every tick for every lineage.
- *Cost:* µs per flip and per-tick check against map area.

**S5. Versioned caches.** Replace `Arc::ptr_eq` keys (§3.6).
- *Check:* a debug or test mode recomputes every cache hit and asserts the same field. Counts
  of recomputation before and after are reported.

**S6. Spatial scans.** `renew_dens` and `litter_den` read only the chunks in their radius.
- *Check:* identical den picks on the fixture worlds.

**S7. Dense bounded queries.**
- B(k) and `path()` move to dense arrays.
- `reachable` / strike-node checks use a bounded A\*.
- *Check:* identical maps and answers on random probes.
- *Cost:* ms per lanternjaw ambush and per pack `choose` against today's.

**S8. HPA\* layer** (L1 and L2; the den, leader and glider unbounded queries; refinement and
re-planning).
- *Check:*
  - **completeness:** a path is returned exactly when start and goal share a component;
  - **validity:** every step is an edge of the current fine graph;
  - the **path-length ratio** against exact over random pairs is reported, not asserted;
  - **re-planning:** after an edit on the planned corridor, the walker's next waypoint is
    valid on the new graph.
- *A/B ecology check* per §8.3 for the ecology and training threads.
- *Cost:* den and leader query ms on wide and on 512².

**S9. Exact clearance prefilter** (§5).
- *Check:* masks identical with and without the prefilter, on all fixtures.
- *Cost:* loftstrider build ms per chunk. Decide D2 from this number.

**S10, optional. Coarse loftstrider nodes** (§6). Only if D2 says so.

**Slice order:**
- S0–S2 are pure refactors with equality checks.
- S3–S5 remove the costs that grow with area for edits and flips.
- S6–S7 are cheap exact speedups.
- S8 is the only slice that changes behaviour, so it lands last, with an A/B.

---

## 10. Sibling invalidations (separate packages, not this plan)

Each of these could consume the same edit log (§3.1) and per-chunk revisions.

- **Live occupancy grid** (`fauna/live_grid.rs:422-436, 507-523`).
  - Today: `terrain_version` sits in its shape key, so a change rebuilds the whole grid and
    clears a grid-sized allocation.
  - With the log: patch only the cells in the dirty columns. The grid already has a `patch`
    path for stand changes. Re-lay pool runs and stands for the affected columns only.
  - Global rebuild only on resize or log overflow.
- **GPU snapshot** (`cubarium/src/sink/gpu/snapshot.rs:214-218`).
  - Today: a terrain revision copies the whole material array and marks the next snapshot
    whole.
  - With the log: keep a material `Arc` per storage tile (or per 32-column chunk). A revision
    copies only the touched tiles, and the snapshot carries a list of dirty tiles so the
    uploader updates only those bricks.
  - Whole copies stay for world swaps.
- **Lend / LaggedWorld** (`cubarium-voxel/src/lend.rs:59-91, 108-118`).
  - Today: a terrain change copies all of `material` and the solid bits, makes the next water
    restore a full one, and recomputes `porous_runs` over the world.
  - With the log:
    - copy only changed cells into the read copy;
    - keep the partial restore valid, since dirty cells join the restore's row set;
    - recompute porous runs only for the dirty columns.
  - The same log should fix the wet-set staleness noted in §3.3.
- **Sky cache** (`SkyMemo`, `cubarium-voxel/src/world.rs:886-893`). `void_runs` (`world.rs:854`)
  follows the same pattern.
  - Today: a version change empties every slot.
  - Sky visibility is non-local. An opened cell changes the visibility of cells whose ray
    hemispheres pass through it, which is a cone above and around the edit up to the
    surface. So invalidate the slots in that cone's columns, with a radius set by the ray
    hemisphere's spread over the height difference.
  - Astra §1.2 is explicit that a fixed small radius is not enough. Fall back to the global
    clear for edits near the top of a tall open column.
  - `void_runs` is per column and becomes exactly local.

---

## 11. Open decisions for Wrysk

**DECIDED by Wrysk 2026-10-18 (D4):** "k i guess lets do (A)": build the exact slices S0–S7 after
ROUTE-GRAPH merges; S8 (HPA* for unbounded queries) and its D1 wait for big-map work. He has
questions on the hierarchy (ground + mesa in one chunk; terrain-sized zones) to settle before S2.

**SETTLED by Wrysk 2026-10-18 (regions):** "it sounded pretty settled that your original plan was gonna
work best." Chunks stay a fixed 32×32-column bookkeeping grid. The hierarchy's units are regions:
connected walkable pieces inside a chunk (ground, mesa top, cave, ledge are separate regions unless a
ramp joins them inside the chunk), each with its own border entrances (§2). No terrain-sized zones.

Bring these to him one at a time.

- **D1. Long-range distances.** Should unbounded queries (den homing, follow the leader,
  glider walks with no step limit) use HPA\* with a corridor-exact step count, accepting
  near-optimal routes, or stay exact at a cost that grows with map area?
  *Recommendation:* HPA\* for those only; everything bounded or local stays exact.
- **D2. Coarse loftstrider nodes.** Do them now as he suggested, or defer until the exact
  clearance prefilter (S9) is measured?
  *Recommendation:* defer. The loftstrider's cost is its build, which the prefilter attacks
  without a behaviour change, and its routing consumers are all local.
- **D3. Event-driven re-reads.** Should the trapped re-read and the litter-den check run when
  nearby terrain changes instead of on their 60 s timers, so animals react to a dig
  immediately?
  *Recommendation:* yes, as its own behaviour slice after S5.
- **D4. When to build it.** S0–S5 pay off on today's maps (flip cost, den-field churn) and are
  pure refactors. HPA\* (S8) matters only for 512²-class maps and digging.
  *Recommendation:* S0–S7 after ROUTE-GRAPH merges; S8 when the first big-map or colony
  thread starts.

**Calls I made, which he may veto:**
- 32-column chunks, full height.
- Graph chunks aligned to future storage tiles but independent of them.
- A solidity-only edit log.
- Synchronous global fallback above 25 % dirty or on log overflow.
- Per-lineage validity bits rather than continuous clearance.
- Reproduce today's row order exactly.
- Bounded exact search for `draw_step`.
- Whole-chunk rebuild granularity first.
