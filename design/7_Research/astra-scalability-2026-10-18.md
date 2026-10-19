---
design_status: exploration
last_reviewed: 2026-10-18
---

# ASTRA-SCALE — independent scalability review

Evidence and proposals, not canon. Written against the working checkout observed at
`2ec471e5`; the supplied inventories describe earlier revisions. Read first:
`fidelity-map-2026-10-18.md`, `../groundcover-field-plan-2026-10-18.md`, and
`../../.claude/ledgers/scale.md`, then the canon rules and decision ledger. Lore was unavailable;
graft supplied code locations, followed by source inspection. No build, simulation, capture,
benchmark, or job was run. The queued scale spike is not evidence for this report.

All savings below are analytical estimates or conditional bounds, **not measurements**.
Existing work is mentioned only where challenged or where an interface constrains a new
proposal. Wrysk's decisions remain in force. In particular, this review does not replace the
approved groundcover representation or artwork, lower visible water's update rate, or move
world rendering into Godot. D-0005 is the active rendering split; it supersedes D-0004.

## Judgment

Cubarium's fidelity is not intrinsically too high for the ecology-builder path. The greater
risk for the colony path is that **a small terrarium's spatial assumptions become global
operations and global ecological coupling**: edits invalidate world-sized data, distant
animals can enter local searches, and disconnected habitats share some world-level state.
Coarser voxels alone will not remove these terms.

For a large continuous map, use chunks for ownership, memory and work scheduling. Keep
ecological resolution independent of camera distance wherever possible. A camera can decide
what is packed and drawn; ecological gradients, interactions and uncertainty should decide
what needs fine simulation. A distant hunt or newly breached stream deserves detail even
when nobody is watching. A visible but undisturbed soil interior usually does not.

Start with finite maps and persistent individuals. Introduce a spatial far-field model only
where its local response to disturbance agrees with the detailed model. Do not make an
unvalidated animal-population simulator a prerequisite for the first 512-square world.

There is also a scale ambiguity worth resolving in product discussions. At 0.125 m, a
512-by-512 horizontal footprint is **64 by 64 m**, with 128 vertical cells making it 16 m
high. It contains 33,554,432 voxels: 4.267 times today's wide-world volume and footprint,
not an orders-of-magnitude jump. In Rust dimension order this is width 512, height 128,
depth 512. Doubling both horizontal dimensions again multiplies the work and memory by four.
Specify desired metres, reachable habitat area, animal density and camera range, as well as
voxel dimensions. A square also changes travel and edge habitat compared with an 80-by-12 m
strip; it is not merely more of the same experiment.

## 1. New scaling terms and consequential corrections

### 1.1 Animals scale with habitat and interactions, not voxel count alone

Let A be usable habitat area, N the number of active animals, R the rays per observation,
L their mean traversed distance, h the terrain voxel size, and f the observation frequency.
Ignoring acceleration and early exits, cone work grows approximately as
`N * f * R * L/h`. At fixed population density, N grows with A. Keeping the same metres and
animal count while doubling h therefore gives roughly a factor of two on ray traversal,
not the factor of eight advertised for volume-bound state. It saves no GRU evaluations.

This distinction is visible in the code:

- `crates/cubarium-voxel-fauna/src/step.rs:1714-1733` constructs the due animal set.
  `:1862-1946` builds an observation and drives a controller for each member; `:1950-1966`
  already parallelizes these reads. `:1985-1988` starts the serial response/reflex phase.
- `crates/cubarium-voxel-fauna/src/senses.rs:2334-2353` multiplies sector, yaw and pitch
  samples; `:2064-2103` traverses fine voxels and resolves terrain, water and occupancy.
- `crates/cubarium-search/src/es/voxel/controller.rs:487-507` already shares runtime GRU
  weights with `Arc`; hidden state and work buffers remain per animal. This is evidence for
  this runtime path, not a claim that every controller implementation shares all weights.

**Challenge — fidelity map §7.** A small inference percentage in training copies does not
justify the permanent conclusion that brains have no scaling lever. The relevant budget is
cost per active animal by species and controller, including its observations and candidate
construction. Removing heuristic bottlenecks can increase inference's percentage without
making inference slower. First retain today's brain model and measure that absolute budget;
batch inference only if it becomes material. For evolution gameplay, diverse policy weights
also reduce the opportunity to batch identical policies. Hidden memories cannot be shared.

There are additional, separate population terms beyond the three reflex fixes underway.
`nest_crowded_at` scans every animal and clutch for a local-radius question
(`crates/cubarium-voxel-fauna/src/step.rs:6957-6979`). If Q nests query in an interval, this is
`O(Q * (N + clutches))`, potentially quadratic when Q grows with N. Host seekers also invoke
host selection per seeker (`:740-792`). This review establishes the nesting scan directly;
it does not claim an exhaustive audit of every mating, social or host query, or a measured
present-day bottleneck. Dense populations at the same map size deserve their own capacity
axis, independent of a bigger-map benchmark.

### 1.2 Mining changes the invalidation regime

**Challenge — the inventory's assumption that terrain changes almost never.** That assumption
is reasonable for the ambient piece, but incompatible with frequent digging, construction
and channel cutting. Three inspected dependencies use a world-level terrain revision:

- `crates/cubarium-voxel-fauna/src/live_grid.rs:422-436`: changing `terrain_version` makes
  the live occupancy rebuild; `:507-523` clears and lays a grid-sized allocation.
- `crates/cubarium/src/sink/gpu/snapshot.rs:214-218`: a terrain revision copies the complete
  material array and marks the following snapshot whole.
- `crates/cubarium-voxel/src/lend.rs:73-91,108-115`: an edit copies terrain, prevents the
  ordinary partial water restore, and invalidates the cached porous runs.

The sky cache also describes whole-version invalidation
(`crates/cubarium-voxel/src/world.rs:886-893`). Thus a one-voxel excavation can have costs
proportional to the whole map even after steady-state optimizations land. This is not the
already-known route-graph refresh problem: it affects sensing, copying, light and publication.
Harvesting foliage alone need not change material; excavation and building are the concrete
triggers here.

The remedy is an **edit dependency footprint**: local geometry revisions and dirty support
faces, plus propagated dependencies for water connectivity, shade and routes. A fixed small
dirty radius is insufficient when a tunnel opens a catchment or a tall obstruction casts
shade. Keep a slower global fallback for genuine large topology changes, not ordinary edits.

### 1.3 Bounded seed cohorts still contain unbounded work in seed abundance

`SeedCohort` stores organic matter, mineral and an arrival-bin timestamp, rather than one
record per seed (`crates/cubarium-voxel-flora/src/lib.rs:263-273`). However,
`age_bank` computes seed count n and performs **n random trials** for attrition
(`crates/cubarium-voxel-flora/src/seeds.rs:785-803`). Cohort memory is bounded while mortality
work can grow with the accumulated number of seeds. Old, productive worlds can therefore
cost more at the same stand count and bank-site count.

Replace those independent Bernoulli trials with a suitable binomial sampler per cohort:
`dead ~ Binomial(n, p)`, using the existing probability and the existing proportional
organic/mineral transfer. This preserves the intended mortality distribution and integer
seed losses. Use a sampler that handles large n and small p without looping over every seed;
a naive binomial implementation would achieve nothing. It will change seeded trajectories,
because the random stream is consumed differently, so it is distribution-preserving rather
than bit-identical.

The seed-bank schedule already uses a due-site wheel (`seeds.rs:319-346,368-388`). Proposing
another generic timer wheel would duplicate existing work. The remaining event burst is the
shower-end flush over all banks (`:390-397`). It must remain responsive to the moisture event;
making all germination rare simply exchanges a workload spike for a recruitment change.

This proposal applies to the cohorts that remain after the approved groundcover conversion;
it does not re-propose that conversion or its seed-density representation.

### 1.4 Resident memory, save peaks and publication copies are different budgets

The fidelity map's world-array estimate is a useful component, not process memory. New
accounting must include sensing, render staging, publication, save cloning, allocator overhead
and transient rebuilds. Source-derived payload arithmetic at the current representation:

| Allocation, before allocator overhead | Wide | 512 × 128 × 512 | Evidence / qualification |
|---|---:|---:|---|
| One world: material + two f64 planes + one populated sky memo, 25 B/cell | 187.5 MiB | 800 MiB | `voxel/src/world.rs:804-806,871-874,886-900` |
| Additional lagged water arrays, 16 B/cell | 120 MiB | 512 MiB | `voxel/src/lend.rs:77-78,100-110`; excludes its other fields |
| Live occupancy and two body-count planes, up to 3 B/cell | 22.5 MiB | 96 MiB | `fauna/src/live_grid.rs:126-133,267-276,508,876-879`; both flavours must have been allocated |
| One packed RGBA voxel plane, 4 B/cell | 30 MiB | 128 MiB | `gpu/src/voxel.rs:705,1051-1053`; not the total renderer |
| One clone of just material and water payload, approximately 17 B/cell | 127.5 MiB | 544 MiB | `session/src/session.rs:1650-1653`; all three layers are cloned |

Paths abbreviated in this table are the corresponding `crates/cubarium-*` paths. Just the
first three rows total about **1.375 GiB** at 512-square when both occupancy flavours and one
sky memo exist. This excludes another world's material and possible memo, plants, ground,
route graphs, water scratch, presentation mirrors, GPU allocations and saving. Do not quote
it as measured RSS or add GPU-resident bytes to a CPU memory figure without distinguishing
them. The approved soil change will alter these numbers; the point is the ownership budget,
not retaining today's arrays.

**Saving is already asynchronous after the clone.** The simulation thread clones world,
flora and fauna before starting the writer (`session/src/session.rs:1650-1659`). The world
encoder materializes a complete Postcard byte vector (`voxel/src/snapshot.rs:63-69`), and
`session/src/store.rs:110-133` writes full layer snapshots. Two dense f64 planes alone contain
512 MiB at 512-square; the save path inspected here has no compression stage. Disk size also
includes materials and organisms. Cloning and serialization can add roughly two payloads
at peak, beyond steady-state simulation memory; asynchronous disk I/O does not remove the
clone pause. Loading also validates and reconstructs active sets
(`voxel/src/snapshot.rs:129-135`).

**Challenge — fidelity map §13.** Moving the pack away from the critical path is not still a
wholly unimplemented idea in this checkout: the hosted snapshot/pack path exists
(`crates/cubarium/src/sink/gpu/hosted.rs:869-913,1092-1109`). Its boundary still copies all
stands, ground, cover and animals (`sink/gpu/snapshot.rs:270-289`). The next scaling question
is the payload crossing that boundary, not whether it has a second thread. A visual packet
should carry renderable state and dirty chunks; it need not carry a complete ecological
`Ground` including seed cohorts. This is distinct from the already-proposed pore sweep.

### 1.5 Perspective and VR expose a different renderer problem

Today's camera API accepts zoom, a 2-D centre and screen dimensions
(`crates/cubarium-godot/src/renderer.rs:148-152`). The world projection uses pixels per voxel,
depth lift and a raster base (`crates/cubarium-gpu/src/voxel.rs:878-889`). This is evidence for
an elevated orthographic presentation, not an implemented arbitrary perspective camera.
Perspective visibility, depth precision, picking, occlusion, transparency and lighting must
be evaluated together; changing the projection matrix alone is not the work.

The Godot bridge copies frame RGBA into `PackedByteArray`
(`crates/cubarium-godot/src/renderer.rs:113-136`). At a hypothetical 1920×1080 RGBA8 raster,
one full-frame byte stream at 60 Hz is about 475 MiB/s. That is arithmetic for **one** copy,
not today's measured traffic or a requirement to render at that resolution. GPU readback,
Godot upload and additional copies are separate. VR adds two views and a latency-sensitive
head-pose loop; doubling a CPU image bridge is a poor default architecture for that path.
Pixel-scale rendering can lower pixel cost, but cannot by itself eliminate bridge latency.

Keep Rust drawing the world, consistent with D-0005. Investigate a GPU-resident frame handoff
or an appropriate native presentation path within that ownership split before committing to
VR. First validate platform/API interoperability; it is not a guaranteed free optimization.
Simulation remains on its own clock, with rendering interpolating transforms. Camera motion
must not demand a fresh ecological tick or a complete-world repack.

### 1.6 Founding can become the first large-map failure

Founding is not just allocation and procedural terrain. The pre-roll settles water, watches
support-site depths throughout a shower and draining, rests the lake, and watches the stream
before planting (`crates/cubarium-voxel-sim/src/habitat.rs:620-637,657-721`). Lake rest checks
1,200-tick windows up to 12,000 ticks (`:378-411`). That is a cap, not evidence every world
takes ten minutes of simulated time. Terrain rejection can retry whole candidates
(`crates/cubarium-voxel-sim/src/found.rs:354-404`). Placement retries already reuse the
pre-roll; do not optimize away a duplication the current code has removed.

The scaling term is approximately `candidate attempts * (generation + water settling +
habitat surveys + placement)`, with water-front travel distance another variable. Total lake
volume convergence does not establish that every remote shore is settled. The code itself
records why a spatial stream watch was necessary (`habitat.rs:704-710`). The stretched
generator spike will test an implementation workload, not the habitat quality or founding
cost of a purpose-designed colony map.

## 2. A concrete architecture for larger maps

### 2.1 Separate storage tiles, ecological patches and render chunks

Use fixed horizontal tiles with vertical bricks/runs as an initial storage and scheduling
structure. Pick their size from working-set and boundary costs, not from a visual distance
setting. Keep fine geometry in the tiles where needed. Do not adopt an octree everywhere
before showing that it beats small dense bricks and implicit empty/uniform regions.

An ecological patch is a different object: a connected part of a support surface, with its
own height/run, substrate, exposure, soil access and reachable neighbours. A floor and cave
roof in the same horizontal tile are not interchangeable. A narrow shore, a tree root's
catchment, and a broad meadow may need different patch resolutions. Storage boundaries
must not create biological walls or forced mixing. Rendering can subdivide or group the
same geometry independently for culling and upload.

Give each resource pool one authoritative owner and expose read-only neighbouring data.
This permits parallel local work without pretending a shared root zone or contested meal is
independent. Chunks alone do not lower the amount of ecology; they make locality, sparse
allocation and bounded publication possible.

### 2.2 The conservative interface is more important than the far-field equations

For a conserved stock in region i, maintain

`M_i(next) = M_i(now) + sources_i - sinks_i + sum_j(F_ji - F_ij)`.

`F_ij` is an amount integrated over an explicit interval, booked once as an outgoing debit
and incoming credit. Store water in volume and organic/mineral stocks in their existing mass
units; coverage and moisture fractions are derived quantities. Organic production and
respiration remain named sources/sinks, rather than a false assertion that biomass alone is
constant. Energy and mineral companions move with the same material at the stock's density.

The practical contract should cover five cases:

1. **Cross-boundary transport:** one owner computes a flux; its neighbour does not compute
   an independent second answer. All simultaneous outgoing claims are limited against the
   donor's available stock before commitment. Clamping two negative pools afterwards can
   conserve neither matter nor competition.
2. **Different timesteps:** accumulate fine-step transfers at a coarse boundary, reconcile
   at a shared time, and limit the coarse step by depletion or a pending boundary event.
   A neighbouring grazer cannot eat a coarse patch's projected regrowth before it exists.
3. **Refinement:** partition the existing stock with nonnegative weights that sum to one.
   Coarsening sums stocks. Repeated refine/coarsen operations create no water, seeds, animals
   or nutrients. Never populate a newly viewed region from carrying capacity.
4. **Commands and animal movement:** harvesting, animal crossings and construction are
   transfers in the same ordering. Harvested tissue enters player inventory, construction,
   waste or a recorded export. An animal crosses once, carrying body, gut, seeds and memory.
   It cannot belong to two owners or disappear between them.
5. **Saving:** take a coherent simulation epoch. Either complete transfers before the
   snapshot or save their pending state once. A visually acceptable mixture of chunk ages
   is not necessarily a valid ecological checkpoint.

These are the transferable parts of finite-volume domain decomposition and multirate
coupling. AMReX's flux registers and refluxing explicitly reconcile time/area-integrated
fine and coarse boundary fluxes; Cubarium can borrow the accounting principle without
adopting AMReX or a full fluid PDE solver. [AMReX, AmrCore documentation](https://amrex-codes.github.io/amrex/docs_html/AmrCore.html#fluxregisters)

### 2.3 A sound far field is a connected habitat model

A useful far field would retain the following sufficient state, initially in small spatial
patches rather than one scalar for the web:

| Retain | Why averaging it away is dangerous |
|---|---|
| Reachable surface components, passage/shore edges and edge traversal costs | Nearby food across a wall is not available food |
| Wet/dry and shaded/lit subareas, root-zone access, recent disturbance | Germination, curing, drowning and shade are nonlinear gates |
| Species-resolved vegetation stocks and occupied area; explicit remaining trees | Equal biomass need not provide equal food or recruitment space |
| Seed cohorts where they still exist, with age and minimum viable packages | Tiny fractional remnants must not become immortal recolonizers |
| Litter/mineral backgrounds plus localized carrion, dead wood and recent deposits | Scavenger search and decomposer niches depend on concentrated resources |
| Animal identities and spatial positions/routes initially | Encounters, memory, reproduction and selection are not recovered from biomass |
| Flux history, pending disturbances and time reached | Catch-up must not double-count transfers or process events in the wrong order |

A patch with half its area below a moisture gate and half above it must not be represented
as uniformly at the mean moisture. The mean can put the entire patch on the other side of
the gate. Use separate habitat fractions or refine at such transitions. Similarly, avoid
uniformly smearing a carcass over a tile: its total mass survives, but a scavenger's encounter
probability and intake do not. These are spatial closure errors, not ledger errors.

This is a connected patch/metacommunity proposal, not permission to reuse the failed
whole-web model in each square. Merely making mean-field boxes smaller does not prove the
within-box interaction law. Fit or check local response functions against spatially explicit
scenes: depleted and rich patches, separated prey refuges, a shore crossing and a disturbance
front. Refine where their approximation error is high. Keep the full model for mechanisms
without a credible coarse closure.

FATES provides a useful precedent for retaining disturbance and demographic heterogeneity
through patches and cohorts; its technical documentation describes splitting disturbed and
intact patches under logging. It does not provide a predator-search or learned-animal model
for Cubarium, and its patches are not automatically Cubarium's connected spatial cells.
[FATES technical documentation](https://fates-users-guide.readthedocs.io/projects/tech-doc/en/stable/fates_tech_note.html)

### 2.4 Spatial water accounting needs a scale-dependent interpretation

**Challenge — calling the already-lumped aquifer/atmosphere simply “done” for every scale.**
The current world has one aquifer, one unlocated atmosphere, one named spring and one named
outlet (`crates/cubarium-voxel/src/world.rs:807-829`). Aquifer head divides stored volume by
whole-world footprint and porosity (`crates/cubarium-voxel/src/config.rs:260-274`).
At increasing map size, a local withdrawal therefore contributes to a shared head rather
than a local drawdown. It may also couple basins that gameplay expects to be separated.
Conserving the global total does not make the location and timing of the effect plausible.

This is not a reason to restore per-voxel pore simulation. Keep the approved soil buckets.
If the colony world contains separate catchments, put groundwater stores on hydrogeological
regions with finite exchange between connected regions; route surface transfers along
actual spill/channel connections. They need not coincide with render or storage chunks.
A small connected terrarium can legitimately remain one region. A common weather forcing
can also remain; regional atmospheric fluid dynamics is not needed just because the map grew.
What matters is stating which transfers are local, which are imposed boundary forcing, and
which are deliberately well mixed.

WRF-Hydro is a precedent for distinct column, terrain-routing, channel and reservoir spatial
frameworks, with explicit transformations between them. Its documentation also warns that
hydrological response changes with resolution. Borrow that separation, not its geographic
grid sizes or all of its physics. [WRF-Hydro model physics](https://wrf-hydro.readthedocs.io/en/stable/model-physics.html#spatial-transformations-aggregation-disaggregation-and-remapping)

This regional coupling is a future proposal, beyond the authorized bucket implementation.
It changes the global-aquifer assumption and needs Wrysk's choice if adopted; it does not
conflict with keeping visible water at every tick.

### 2.5 Off-camera animals: keep individuals first

An animal off camera should initially be the **same animal with the same ecological update**,
but without pose construction, animation or frame publication. Optimize its actual spatial
queries and occupancy representation first. The current controller path already excludes
sleeping and attached animals (`fauna/src/step.rs:1722-1728`); there is no new saving to claim
by proposing that exclusion again.

For a later reduced ecological tier, retain ID, species/genotype/policy identity, age, body,
reserve, gut and mineral stocks, reproductive state, relationships, destination and location
within a reachable component. Preserve recurrent memory. A long movement segment must
stop at the earliest relevant contact, food depletion, water change, crossing or life-history
event. Interacting animals enter the same detailed neighbourhood before their interaction,
even off camera. A predator at a chunk boundary cannot be absent from a prey's warning range.

**Challenge — fidelity map §§9 and 15.** Analytic route motion and lower-rate sensing are not
automatically low-loss for learned animals. A recurrent controller's memory advances at its
decision cadence. Freezing it while integrating metabolism, or inventing a later hidden
state from averaged inputs, changes behaviour and selection. Continuing all recurrent steps
with suitable observations retains that cost. There is no general exact closed-form skip.
Use a reduced policy only as an explicitly validated approximation, with its own training or
compatibility evidence. Path 1 should be especially reluctant to swap out the very behaviour
being evolved. Threat detection and safety-critical movement need their own bounded cadence;
making them depend on visibility would let the player change predation by turning away.

If population eventually requires cohorts, treat that as a separate product/model decision.
Rare species, predators, colonists, named/trained animals and meaningful lineage variation
should stay individual. Statistical groups for abundant interchangeable animals can carry
integer counts and conserved stocks, but exact individual histories and learned memories
cannot be recreated on demand. Camera-driven re-instantiation must never reroll survival,
genes or reserves. This report recommends **against** starting the colony architecture with
that loss of identity.

There is no promise of constant simulation cost as area grows. If every patch has active
animals or strong interactions, every patch may need detail. Any saving estimate must use
the measured fraction of ecological work eligible for reduction, not the fraction outside
the camera frustum.

### 2.6 Scheduling, overlap and deterministic ownership

The present overlap is already more careful than “copy the whole world every tick.” It swaps
read arrays and normally restores only wet cells and porous runs
(`voxel/src/lend.rs:58-94,108-161`). Plant read/planning and animal reads share the lagged
world; the finish stages then commit biology (`voxel-sim/src/lib.rs:1182-1235`). Water
withdrawals are limited against the live stock, and shortfalls are settled afterwards
(`:1253-1267`). Preserve that reconciliation when ownership becomes spatial.

Larger maps increase **wall-clock** work, not the simulated age of a one-tick lag. The new
danger appears if a remote chunk is allowed to advance seconds while another consumes its
stale state. Give every read an explicit time and version. Choose local coarse intervals
from time to depletion, threshold crossing and next interaction, with conservative boundary
reservations. A plant cannot finance growth with water that another chunk already withdrew.

For parallelism, read a stable epoch, calculate local proposals, then resolve conflicts in a
stable order. Partition most work spatially, but group coupled jobs when roots, meals or
animal interactions cross boundaries. Use global entity/site IDs and keyed randomness so
worker order does not choose outcomes. Current per-animal parallel reads followed by serial
ordered writes are a useful precedent, not proof the complete simulation is deterministic
under arbitrary rescheduling. Disjoint jobs can commute; contested actions cannot.

**Challenge — treating amortised phase means as a responsiveness budget.** A plant step every
40 ticks still puts work into a burst. Multiplying its amortised time by 40 describes accumulated
phase work, not necessarily a stopwatch measurement of the whole overlapped tick. The relevant
acceptance measures are worst/p95 tick, command latency, publication age and frame latency.
Keep these separate from throughput. Spreading computation across tiles is useful, but
publishing partially grown vegetation before other tiles reach that same ecological instant
changes which animal eats first. Either stage results for a common commit or declare and
validate a multirate model. The existing proposal to slow/stagger plant processes is not an
automatic remedy for this ordering issue.

Memory bandwidth also bounds overlap. A dense 16-byte water copy at 512-square moves about
1 GiB counting its source read and destination write; doing that at 20 Hz would imply about
20 GiB/s before other traffic. **That is the full-copy case, not the ordinary current tick.**
It matters for edit-triggered fallbacks and for avoiding similar unconditional publication
copies. Additional workers cannot multiply memory bandwidth indefinitely. Factorio's
documented attempt to parallelize electric networks found exactly this limitation, after
first having to group networks sharing consumers to preserve deterministic outcomes.
[Factorio Friday Facts 421](https://www.factorio.com/blog/post/fff-421)

## 3. What standard game practice actually transfers

| Precedent | Transfer to Cubarium | Limit of the analogy |
|---|---|---|
| Minecraft separates render distance, simulation distance and always-ticking areas | Chunk residency, culling and an explicit distinction between drawing and updating | Freezing off-range crops, water or entities would let the camera suspend ecological consequences; do not copy that rule |
| RimWorld's world caravans coexist with multiple active local maps | Different representations for travel and local interaction; persistent party/inventory ownership | This is a world/local-map distinction, not evidence that hiding a local animal is biologically equivalent to simplifying it |
| Dwarf Fortress has off-site activity and has batched/offloaded off-site births and conceptions | Event scheduling and an explicit boundary between local detail and world activity | Its world history is not proof of conservative continuous hydrology across a freely traversable voxel map |
| Factorio groups dependent simulation work and optimizes unchanged state | Ownership, invalidation and deterministic grouping before more threads | Memory-limited global fields and coupled consumers still resist parallel speedup |

Primary sources for those specific precedents:
[Minecraft creator documentation](https://learn.microsoft.com/en-us/minecraft/creator/documents/simulationrenderdistanceguide?view=minecraft-bedrock-stable),
[Ludeon's Alpha 16 description](https://ludeon.com/blog/2016/12/rimworld-alpha-16-wanderlust-released/),
[Bay 12's July 2018 development notes](https://www.bay12games.com/dwarves/dev_2018.html), and
[Factorio's optimization account](https://www.factorio.com/blog/post/fff-421).
These are bounded historical examples, not claims about every detail of those games' current
engines. **Challenge — fidelity map §15:** describing RimWorld and Dwarf Fortress together as
“full sim everywhere, cheap representation off-screen” is too broad to support an architecture.

## 4. New fidelity/representation proposals: expected effect, saving and test

These proposals are distinct from the existing water, groundcover, route, cadence and pore
packing shortlist. Tests here are proposed future checks, not work performed for this review.

| Proposal | What replaces what; expected visible/ecological effect | Conditional saving | Discriminating test |
|---|---|---|---|
| **Hierarchical perception geometry** | Replace DDA traversal of known empty spans with brick-level occupancy/terrain/water summaries, descending to the existing fine query at possible hits. Keep current rays and answers first. Later, separately consider a coarser foliage transmittance proxy outside contact/threat range. Exact empty skipping has no intended loss; a proxy changes partial occlusion and learned inputs. | If fraction q of ray steps traverse certified-empty bricks of side b, traversal work is roughly `(1-q)+q/b`, plus hierarchy overhead. q=0.75 and b=8 gives about 2.9× on that traversal component, not on all fauna. Dense scenes may gain little. | Exact path: compare all hit identities, distances and sector readings across ledges, water surfaces, small bodies and the wrapped seam. Approximate path: compare observation errors, encounter/kill rates and resource acquisition under fixed policies; reject systematic blindness to small prey. |
| **Local edit dependency revisions** | Replace world-wide invalidation for small material edits with local versions and propagated dependency updates. Representation and ecology remain the same. | For a local affected fraction e, relevant rebuild work can approach e of the global work plus bookkeeping. Opening a major connection may still cost globally. | Dig one voxel in maps of increasing area; count touched cells/caches and measure edit latency. Also breach a retaining wall: all physically affected downstream areas must update, even across many tiles. |
| **Topology-preserving ecological patches** | Replace uniform fine far-field work with the connected patch contract in §2, retaining fine habitat discontinuities and all relevant stocks. Keep individual trees and animals initially. Expected loss is subpatch variation; refine where that loss changes a gate or interaction. | If fraction f remains detailed and eligible coarse work is r times cheaper, its normalized cost is `f+(1-f)/r`, before boundaries and transfers. This does not include irreducible individual-animal costs. | Two habitats with equal totals but different connectivity, a dry/wet split at a germination threshold, and an upstream harvest/channel edit. Compare local trajectories and downstream arrival times, not only world totals. |
| **Binomial seed attrition** | Replace per-seed random mortality loops with per-cohort count draws, preserving integer mortality and paid transfer to litter. No intended visual effect; same distribution, different seeded history. | Mortality sampling ceases to be linear in seeds per cohort with a suitable algorithm. Total seed-bank speedup is unknown because germination and indexing remain. | Check n=0/1, p=0/1, large n/small p; distribution mean/variance and extinction probability; organic/mineral/energy transfer for every outcome. Keep maximum-age expiry and small residual handling. |
| **Implicit empty storage and coherent chunk snapshots** | Replace globally allocated inactive dynamic planes with absent/uniform chunk state and compact active bricks; replace whole-world save cloning with immutable chunk versions at one epoch. Keep arithmetic precision for authoritative conserved stocks. No intended ecology or image change. | Dynamic memory can track populated bricks rather than V; a fraction p allocated yields roughly p of those plane bytes plus metadata. Snapshot cloning can approach changed chunks plus metadata. Dirty water may still cover most wet chunks. Compression's ratio is unknown. | Memory accounting for simulation, save and load peaks; round-trip a snapshot while an animal and water cross boundaries. Compare stocks, controller memories and pending events. Verify empty/solid implicit reads and first activation. |
| **Resident scene and camera-budgeted publication** | Replace complete ecological snapshots for rendering with chunk visuals plus visible/near-visible model records and dirty updates. Keep today's tuft assets and organism resolution. Retain off-frustum shadow/emission contributors that affect the image. | Publication/packing of local data can track visible plus dependency chunks; rendering need not scale with total map volume. A full overview and distant lighting can reduce this saving. A GPU frame bridge could remove CPU frame copies, subject to platform feasibility. | A deterministic camera fly-through, fast turn, zoom-out and return to a long-unseen patch; measure frame age, bytes uploaded/read back and p95 frame time. Check stable identities, lighting, water continuity and absence of reconstruction pops. |
| **Local animal interaction queries** | Replace whole-population scans for bounded-radius crowding/contact queries with a shared spatial index, returning the same candidates and stable tie order. No intended behavioural loss. | `O(Q*N)` becomes index maintenance plus roughly `O(Q*k)` local candidates under bounded density; dense gatherings remain expensive. This is independent of the fruit/vine and ambush fixes underway. | Equal-density populations in increasing map areas; compare candidate sets and chosen outcomes including clutches, seam neighbours and dense packs. Verify the index updates at the appropriate pre/post-movement epoch. |
| **Constructive regional founding** | Replace global trial-and-relaxation where possible with terrain generated to explicit catchment/habitat constraints, conservative initial water placement, and bounded local settling of uncertain fronts. This changes the starting-world distribution and therefore requires ecological comparison. | Potentially removes thousands of whole-world pre-roll steps and rejected worlds; no numerical speed claim without phase/attempt timings. | Before any long sim, inspect reservoir volumes, flooded recruitment sites, connected refuges and founder reach. Compare initial spatial distributions, then the first storm/dry-down response; do not accept a quick start that only looks settled in total lake volume. |

For perceptual coarsening, keep the exact hierarchy and the approximate proxy as separate
experiments. A coarser semantic sensor grid is a new modelling choice; it must not silently
replace fine water/terrain contact tests. Its resolution should follow the observer's body
and sensory scale, not the renderer or camera. No estimated gain above requires reducing
the live water cadence on screen.

## 5. Challenges to the groundcover plan and existing ranking

### 5.1 Representation approval does not prove the proposed closure laws

**Challenge — groundcover plan §3.3.2 and §3.9.** Replacing a lateral root footprint with the
top bucket of one column changes access to water and competition with woody roots. The
plan itself distinguishes “buckets of columns in the footprint” from “one read and one
debit” (`groundcover-field-plan-2026-10-18.md:199-207,344-361`). It is not merely faster
evaluation of the same root aggregate. The problem is acute for cover beside a wet pocket,
and for rock-supported cover whose water lies in neighbouring soil.

Keep the approved cover field, but make root-access weights explicit. Shares can be
precomputed and queried cheaply on the new bucket grid. Test adjacent wet/dry columns and
rock/soil boundaries before judging only the whole-world drought total. This questions a
plan detail, not Wrysk's decision that the three covers become fields.

**Challenge — groundcover plan §3.5.** Matching foliage totals and bite size does not preserve
the existing intake fraction “by construction” (`:299-305`). Distribution, mouth-band
access, local refuge, defence and animals' search determine accessible food. A concentrated
patch and an evenly spread stock can have the same total while producing different travel,
intake and predation. The proposed test must include local depletion and the resulting
resource-seeking behaviour, not reward movement itself. Judge whether food distribution
makes searching pay, as Wrysk's working policy requires.

**Challenge — seed-density and fractional-cover tails.** A pure first-order seed-density
decay can leave arbitrarily small positive remnants, whereas current cohorts have maximum
ages and whole-seed losses (`flora/src/seeds.rs:757-815`). Continuous cover can similarly
make local extinction hard to reach. Preserve a deliberate viability/extinction rule and
return discarded residual organic/mineral stock to the correct pool. This need not restore
individual groundcover identities; it makes their loss of identity ecologically explicit.
Test complete patch removal followed by no immigration, and recolonization from a real
neighbouring source. A residual epsilon must not recreate a meadow for free.

**Challenge — field units are ambiguous.** The plan describes P/W/Q as stocks “per unit
cover,” then proposes foliage tending to `alpha * W_s * c_s` (`:170-174,213-216`). Decide
whether W is a cell-total stock or a density on occupied area. Multiplying a cell-total W
by c a second time suppresses sparse patches; failing to weight a density invents stock.
Define the integrated mass once and derive cover-dependent capacities from it. A refinement
test should give the same initial income/capacity for the same physical patch represented
as one cell or four, apart from explicitly modelled spatial effects.

### 5.2 The cheapest conservative representation is not always the cheapest safe model

**Challenge — fidelity map §11.** Recent deposits are not the only reason to keep a litter
or mineral hotspot. Old dead wood can still feed a spatial fungal niche, and an old carcass
can still be the only reachable protein source. “No stand and no recent deposit” is not a
sufficient coarsening predicate. Keep resource concentrations when their consumers can
resolve them, or retain a localized component beside the background field.

Decomposition itself can be evaluated lazily between interactions, but that requires paying
its mineral release before a root, fungus or detritivore reads the pool. Current decomposition
uses tick-start stock, caps against remaining stock, and handles fragmentation and current
energy/mineral density (`flora/src/step.rs:4129-4182,4194-4221`). An exponential jump is a
different integrator from today's linear step; it is not automatically exact. Deposit,
fragmentation, feeding and release events must divide the interval. This is a caution about
the existing slower-clock idea, not another generic recommendation to slow litter updates.

**Challenge — fidelity map §16's confidence in matched training approximations.** Giving two
training twins the same frozen/coarse environment removes one source of comparison noise;
it does not establish unbiased ranking relative to the live world. One policy may exploit
the frozen resource or delayed flood more than another. Check rank agreement and transferred
behaviour across live/coarse conditions. Do not infer fidelity merely because the twins match.

**Challenge — flyer saving arithmetic.** Changing a 0.05 s controller period to 0.1 s halves
its evaluations; it does not remove four fifths as stated in fidelity map §6. The 80% saving
would correspond to 0.25 s, with a different reaction-latency cost. This report does not add
either rate change to the new shortlist.

**Challenge — the u128 height limit is stale.** The current lend implementation explicitly
handles multiple row-mask words (`voxel/src/lend.rs:122-138`). Fidelity map §14 should not
use a one-word 128-row cap as a current architectural limit. This observation is not a claim
that every rendering, geometry or content path has been validated on arbitrarily tall worlds.

### 5.3 What would overturn the proposed ranking

The post-fix measured critical path should decide immediate implementation order. Water-only
savings cannot reduce a tick below its remaining biology leg; reducing biology may expose
water as the next limit. Headless steady-state timing does not answer save responsiveness,
mining latency or camera/VR capacity. Treat these as separate workloads, not one score.

The current evidence does not establish which ecological stocks are growing without check
under the new architecture: none was simulated. Future comparisons should explicitly track
foliage, seed bank, litter, dead wood, carrion, mineral and water distributions and their
responding roles. Excess edible foliage should engage herbivores; litter should engage
shredders and decomposers; wood/fungal stock should engage the wood–fungus–cap-consumer path;
carrion should engage scavengers; inaccessible mineral requires a return/uptake pathway.
If a coarse model removes the role's access to a hotspot, retuning a global decay constant
would hide the spatial error. Do not score animals for moving, biting or killing; evaluate
resource availability and ecological outcomes.

## 6. Minimal future validation that distinguishes the models

Do these as small mechanism scenes before population comparisons; no long study is required
to discover a broken boundary transfer or a camera-dependent kill.

- **Boundary conservation:** rainfall and roots compete for a donor; two animals take the
  same meal; water and an animal cross a coarse/fine boundary; a harvest enters inventory.
  Check nonnegative stocks and balanced paired transfers, including a save/load at the seam.
- **Spatial falsification:** identical totals with a wall moved, a narrow wet refuge removed,
  or food concentrated in one reachable patch. The outputs should differ for the right
  physical reason. A far field that reports identical ecology has discarded necessary space.
- **Observer test:** replay identical commands with different camera paths. Rendering-only
  changes should leave simulation state identical. Approximate ecological LOD must at least
  avoid systematic differences in survival, intake and downstream effects; if camera motion
  changes those, drive refinement by ecological criteria instead.
- **Scheduling test:** compare worker counts and reversed independent-task order on a short
  fixture, using stable conflict order. Exact optimizations should agree; a binomial or
  coarse-model change instead needs its declared statistical/approximation test.
- **Scaling accounting:** record active animals by kind, observation count, rays/visited
  cells, local-query candidate counts, seeds per cohort, dirty tiles, copied bytes and
  resident/peak memory. Include quiescence, a crowded feeding site, a storm, an edit, a save
  and a camera reveal. Mean tick alone hides most of these failure modes.

For ecological approximations that survive those scenes, use paired saved-world continuations
under the project's existing study policy, covering the mechanism's actual slow clock.
Preserve local extinction, recruitment, travel/encounter and depletion patterns as well as
ledger closure. Conservation is necessary; it does not validate ecological equivalence.

## 7. Ranked shortlist — new work only

This ranks expected value and dependency, not a claim of measured speedups. The approved
in-flight work is not re-ranked here.

1. **[Both] Make animal perception scale with encountered structure.** Start with exact
   hierarchical empty-space queries; budget observations per active animal before considering
   approximate sensory geometry. This directly addresses a remaining population × ray term.
2. **[2; useful to 1] Make terrain edits invalidate their dependencies locally.** Continuous
   excavation otherwise turns a quiet-world optimization into repeated world-wide work.
3. **[2] Establish conservative tile ownership and connected ecological patches.** This is
   the foundation for spatial far-field work, regional water coupling and safe multirate
   execution; keep persistent individual animals in the first version.
4. **[Both] Aggregate seed mortality draws by cohort.** Bounded cohort memory currently
   hides work proportional to individual seed abundance; binomial sampling removes that term
   without replacing the intended mortality distribution.
5. **[Both] Budget resident state and adopt coherent chunk snapshots.** Sparse/uniform
   dynamic storage and immutable snapshot versions address memory limits and save pauses
   that steady-state timing misses.
6. **[2; VR especially] Design resident scene publication and the frame bridge for a moving
   camera.** Perspective and VR are new presentation workloads; cull and publish locally,
   retain the approved look, and avoid making frame latency depend on simulation completion.
7. **[Both] Localize bounded-radius animal interaction searches.** Nest crowding already
   demonstrates a global-population scan for a local question; preserve exact candidate
   sets while removing the potentially quadratic population term.
8. **[2] Found large worlds from explicit catchment and habitat constraints.** Replace
   avoidable whole-world rejection and relaxation with constructive initialization plus
   local validation, while checking the changed initial-world distribution.

For path 1, prioritize 1, 4, 5 and 7 and keep the present ecological granularity until a
measured limit justifies more approximation. For path 2, 2, 3 and 6 are architectural work
that a faster steady-state tick will not substitute for. None requires abandoning the
fine organism graphics or slowing water that is on screen.
