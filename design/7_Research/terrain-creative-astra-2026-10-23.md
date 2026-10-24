---
title: Terrain creative pass — Astra
design_status: exploration
date: 2026-10-23
author: Astra
decision_refs: []
---

# Build the country around the water

**My recommendation is a hybrid generator: editable height and terrace layers for the whole landscape, followed by local volume operations for roofs, undercuts and passages. Start with Drowned terrace country, targeting Flux reference 1; then use the same layers to make valley lakes and mesa/canyon country.** Keep the newer pipeline's useful basin, routing and containment machinery. Replace its distribution of landforms, not merely its noise settings.

The rejected maps are composed as isolated features on a background plane. The original terrarium is composed as a substantial, connected mass with places cut into and through it. That difference survives changes in camera, planting and surface roughness. A map can have a tall peak and still feel overwhelmingly flat.

This is a proposal for Wrysk to judge, not a design decision. The brief's late input explicitly permits edited heightfields and establishes all six Flux directions as liked references. I read the canon index and decision ledger; neither makes a particular terrain algorithm binding here. Earlier strip composition and camera assumptions are historical context, not restrictions on this wrapping square and free camera.

## What I inspected

- All 20 bare/populated sheets: scarp, ridge, massif, crater and shared plan, seeds 1 and 2.
- Both original terrarium references: [512](../../art/gen/runs/reed-habitat-2026-10-23/512-sheet.png) and [wide](../../art/gen/runs/reed-habitat-2026-10-23/wide-sheet.png).
- The six Flux sheets and their [overview](../../art/gen/runs/terrain-concepts-2026-10-23/flux3/overview.png) and [prompts](../../art/gen/runs/terrain-concepts-2026-10-23/flux3/prompts.md).
- The terrarium feedback memory, the [earlier generator exploration](astra-terrain-generators-2026-10-23.md), relevant code spans, existing generation logs and founding traces. I did not read the other creative worker's document.

Some captures show repeated torus copies; those are not additional independent landforms. Cameras also differ. These observations are qualitative, not purported measurements of relief coverage from screenshots. Several low views in the old 512 sheet are occluded inside terrain; the wide sheet and unobstructed views make the useful comparison.

## 1. Why the new maps fail

### The missing thing is substantial middle ground

Scarp has the strongest cliff face, but its long narrow feature leaves a large blank surround. Ridge makes a crest and rounded shoulders without enough inhabited ledges between summit and plain. Massif reads as a few low mounds with vegetation belts. Crater gives water more presence, but still reads as a rim-shaped object placed on an otherwise uncommitted floor. In the populated sheets, rings of plants and little tree clusters emphasize the same isolated features. Adding more plants would conceal some emptiness without supplying the missing terrain.

The old terrarium gives the eye several successive places: shore, steep wall, a shelf with soil, another wall, a passage, a higher shoulder, a peak. Large water occupies a coherent space between those masses. Its overhangs have enough rock above and beside them to read as architecture made by geology. It also carries the user's useful massing preference: a dense lower body, busy middle, fewer high accents. The new maps retain the accents and lose much of the body.

### Specific causes in the shared pipeline

| Cause | Evidence | Consequence |
|---|---|---|
| Relief is added to a constant base using compact radial or curve supports. | [`fields.rs:129`](../../crates/cubarium-voxel/src/terrain_plan/fields.rs#L129), through 191. | Beyond the supports, the world returns to nearly the same elevation. There is no region-wide arrangement of lowland, shoulders and upper country. |
| The support falls off much faster than its radius suggests. | Wendland kernel at [`fields.rs:73`](../../crates/cubarium-voxel/src/terrain_plan/fields.rs#L73). | At half the radius, only 18.75% of peak relief remains; at three quarters, 1.5625%. A nominal 15 m radius, 7 m hill adds only 1.31 m halfway out. Its significant mass is much smaller than its footprint parameter sounds. |
| The background detail is tiny relative to the world. | Defaults: broad amplitude 0.15 m, ridged amplitude 0.08 m, wavelength 16 m, [`fields.rs:49`](../../crates/cubarium-voxel/src/terrain_plan/fields.rs#L49). | This can roughen the plane; it cannot establish another useful elevation or a substantial cliff. |
| The principal constructions are still single-valued heights. | Height-column fill at [`finish.rs:317`](../../crates/cubarium-voxel/src/terrain_plan/finish.rs#L317). | Material strata do not by themselves produce ledges or overhangs. Rounded input heights become rounded solid mounds. |
| Local hollows cannot supply missing parent masses. | Bounded subtraction at [`finish.rs:506`](../../crates/cubarium-voxel/src/terrain_plan/finish.rs#L506); one small hall in massif at [`massif.rs:248`](../../crates/cubarium-voxel/src/terrain_plan/massif.rs#L248). Ridge's plan leaves its frame list empty, [`ridge.rs:126`](../../crates/cubarium-voxel/src/terrain_plan/ridge.rs#L126) through 287. | Having an arch primitive in the library does not mean the map contains a visible arch, a broad roof, or enough rock to support one. |
| Larger layouts repeat a motif at a fixed cell scale. | Ridge [`ridge.rs:126`](../../crates/cubarium-voxel/src/terrain_plan/ridge.rs#L126), massif [`massif.rs:130`](../../crates/cubarium-voxel/src/terrain_plan/massif.rs#L130), crater [`crater.rs:144`](../../crates/cubarium-voxel/src/terrain_plan/crater.rs#L144). | Expanding to 1024² risks a grid of separated objects. More copies do not automatically become a connected landscape. |

The old generator explicitly constructs shelf/riser profiles and combines them with masses and spires ([`terrarium.rs:1184`](../../crates/cubarium-voxel/src/terrarium.rs#L1184)); it then lays terrain, cuts halls and arches, and finishes the solid ([`terrarium.rs:1258`](../../crates/cubarium-voxel/src/terrarium.rs#L1258)). Recover that *sectional vocabulary* without importing its old strip layout or repeating equal storeys.

### Why a large basin parameter produces a tiny round lake

The default plan has base height 2.5 m, a 10 m radius basin with depth 1.75 m, and intended water level 1.75 m ([`mod.rs:103`](../../crates/cubarium-voxel/src/terrain_plan/mod.rs#L103)). Ignore noise, overlaps, erosion and quantization for a moment:

`bed(r) = 2.5 − 1.75 K(r / 10)`

Water only covers the part where `K > 0.75 / 1.75`, which occurs roughly inside `r = 3.5 m`. That is about 39 m², under 1% of the 4096 m² world. **A 20 m diameter deformation is not a 20 m diameter lake.** This is an explanatory calculation for the default primitive, not a measurement of any capture's final lake.

Ridge still stamps circular bowl nodes ([`ridge.rs:205`](../../crates/cubarium-voxel/src/terrain_plan/ridge.rs#L205)); scarp overlaps two circular cuts ([`scarp.rs:404`](../../crates/cubarium-voxel/src/terrain_plan/scarp.rs#L404)); crater combines displaced supports ([`crater.rs:264`](../../crates/cubarium-voxel/src/terrain_plan/crater.rs#L264)). They can depart from a perfect circle, but the wet contour still inherits a smooth compact dent. Final water levels are constrained by actual spill elevations ([`finish.rs:267`](../../crates/cubarium-voxel/src/terrain_plan/finish.rs#L267)). Increasing depth, radius or water level independently is an unreliable way to compose a lake.

**Design the intended wet footprint, shore section, sill and available water volume together.** Make the lake occupy a branching lowland between substantial land masses. A shallow 20–30 m wide lake can be visually large without consuming the water budget of a deep cylindrical pit. Raising a global datum until every dent looks full would instead drown the connecting habitat.

## 2. Useful ideas from other games and tools

### Minecraft: distributions and density, not a larger noise amplitude

The 1.18-era terrain system combines coherent continentalness, erosion and peaks-and-valleys signals through splines that control terrain offset and shape. Continentalness organizes broad land/water position; erosion selects flatter versus more mountainous regimes; peaks-and-valleys introduces ridges and hollows within them. Here “erosion” is a control signal, not a hydraulic erosion simulation. The 3D density stage permits shapes a single height cannot express. This is the conceptual architecture behind the noise router; exact data formats have changed since 1.18. Henrik Kniberg's developer explanation separates terrain shaping and 3D noise at approximately 13:04 and 17:37. [Developer presentation](https://www.youtube.com/watch?v=CSa5O6knuwI).

Mojang documents noise caves alongside older carvers and canyons, and aquifers with local water levels independent of sea level. Terrain shape is separated from biome selection, allowing biomes to fit geography. [Official 1.18 release notes](https://feedback.minecraft.net/hc/en-us/articles/4415128577293-Minecraft-Java-Edition-1-18).

**Transfer:** use editable response curves to allocate substantial areas to shore, lower shelves, upper shelves and peaks; then add density only where the desired section requires it. Let soil, exposure and water determine planting opportunities. A 64 m world needs these transitions compressed into tens of metres. Minecraft's aquifer idea is useful for separate basins; its generated water arrangement is not a substitute for Cubarium's conserved inventory and live flow. We should not spend 33 million expensive density evaluations to discover the same macro composition a few height layers can establish.

### Dwarf Fortress: geography first, local detail with a reason

Tarn Adams described a sequence starting with elevation, temperature, rainfall and drainage fields; rainfall gains orographic effects and rain shadows. In that account, the drainage parameter is another fractal field, distinct from computed river flow. Preliminary erosion routes lower obstructing terrain; the later river construction establishes paths, lakes, tributaries and flow, and biomes follow the resulting conditions. This is a historical developer account, not a claim to reconstruct the current closed-source implementation. [Developer interview, 2008](https://www.gamedeveloper.com/design/interview-the-making-of-dwarf-fortress).

The earlier development log also describes using global and intermediate-scale information when placing rivers in local maps. [Bay 12 development log, March 16–17, 2007](https://www.bay12games.com/dwarves/dev_2007.html).

**Transfer:** a small catchment graph should exist before local shore detail. It gives each lake a receiving area and each overflow a destination. Moisture and sediment then create distinct growing places. Do not copy an ocean-at-the-edge assumption onto a torus, or simulate continental climate to decide where a 64 m garden gets a damp shelf. We need coherent local consequences, not DF's world-generation scope.

### WFC: useful for assembling a vocabulary, insufficient for inventing one

WFC propagates local compatibility constraints and collapses choices, commonly choosing a low-entropy location next. Contradictions can require restart or backtracking; the general constraint problem has no universal cheap solution. The author's repository documents uses including Bad North, Caves of Qud and Townscaper, and a Bad North heuristic for keeping the observed zone navigable. It is not evidence that these games all synthesize natural terrain from raw voxels. [Author's implementation and applications](https://github.com/mxgmn/WaveFunctionCollapse).

**Transfer:** optionally arrange 4 m regions on a 16×16 grid at 512², or 32×32 at 1024². A module could express “shelf meeting gorge,” “two-level shoulder,” or “lake inlet beneath an arch.” Ports need height, slope, passage clearance and water connections, not just matching pictures. First choose the catchments and broad massing; let WFC fill that structure with compatible local variations. Make both axes periodic during solving. Cap work and retain a direct graph-based fallback.

Local adjacency does not establish a globally decreasing river, a conserved water budget, or accessible food across the map. Adding those constraints is additional design and solver work. An authored library of bland slopes would yield compatible bland slopes. I would build the landscape vocabulary before spending the first iteration on WFC.

### World Creator, Gaea and Houdini: edit a compact representation

World Creator advertises a GPU-based real-time terrain workflow with layered, non-destructive editing. That is useful evidence of the intended interaction model, not a benchmark against our hardware or workload. [Official product page](https://www.world-creator.com/en/index.phtml).

Gaea's Erosion 2 documentation describes GPU execution with CPU fallback, including when VRAM is inadequate. Its erosion documentation also addresses retaining recognizable terrain across preview/final resolutions and physical scales. Those are precisely the properties an editable generator needs. [Erosion 2](https://docs.gaea.app/using/using-gaea/understanding-erosion/erosion_2/), [erosion reference](https://docs.gaea.app/reference/nodes/simulate/erosion).

Houdini's heightfield erosion exposes hydraulic and thermal effects, masks and resulting sediment/flow layers. Its workflow includes freezing an intermediate result. SideFX also explicitly recommends introducing features at successive scales: projecting a few shapes into raw noise need not supply enough interesting erosion obstacles. Copernicus supplies GPU image operations, with documented limitations; that does not mean every terrain node or arbitrary 3D operation is real-time. [Erosion node](https://www.sidefx.com/docs/houdini/nodes/sop/heightfield_erode.html), [terrain creation](https://www.sidefx.com/docs/houdini/heightfields/creation.html), [Copernicus heightfields](https://www.sidefx.com/docs/houdini/heightfields_cop/index.html).

**Transfer:** edit height, terrace phase, rock resistance, lake footprint and channel masks as cached 2D layers. Preview without founding an ecosystem. A 512×512 scalar float field is 1 MiB; a 512×128×512 float volume is 128 MiB, before any other fields. Efficient parallel image operations and avoiding unnecessary recomputation matter as much as choosing GPU over CPU. Preserve the landforms during erosion using resistance and regional masks. Use bounded voxel operations only for features that actually need them. Their marketing does not establish a time for our full geometry, containment, habitat and population pipeline.

### Veloren: a particularly relevant separation

Veloren's published world-simulation source contains regional erosion, a later smaller-scale erosion pass, saved altitude/basement data, and lake/drainage analysis. Local column and block generation consumes that regional result. [Primary Rust source](https://docs.veloren.net/src/veloren_world/sim/mod.rs.html).

**Transfer:** cache the expensive geological result and refine it into local material and voxel detail. Preserve metre-scale features when increasing the number of samples. Its ocean and boundary assumptions would need replacement for periodic catchments; copying a complete world simulator is unnecessary.

### Atlas-MapGenerator: a small reference, not the solution

The supplied link redirects to an archived C++ project, archived January 5, 2023. Its documented scope is pixel world maps with height, temperature, humidity, biomes and editable settings, using FastNoiseLite. It is a useful compact example of exposing fields and presets; I found no basis in that scope for treating it as a source of voxel overhangs or live-water generation. [Project README](https://github.com/StoicDev01/Atlas-MapGenerator).

## 3. The shared architecture

### A. Compose regions, water and usable height together

Work in metres on a periodic domain. Start with an editable coarse map of broad rock bodies and negative spaces, a catchment graph, and a few distinct height ranges. Use periodic noise and wrapped distances for local variation. Curves crossing an edge continue into their periodic image; filtering, erosion and graph neighbors also wrap. Joining only the last row of a finished map would not establish this continuity.

For an initial stacked-mass study, try one principal water footprint occupying roughly 15–25% of the plan, broad connected shoulders, and one or two high accents. These are starting controls for a composition, not fixed acceptance quotas; the marsh concept deliberately uses more water. Leave considerable land at intermediate elevations. The user wants a landscape, not tall objects separated by a parking lot.

Choose terrain amplitudes with the 16 m ceiling in mind. Shore around 2–4 m, several inhabited shelves around 5–9 m, and limited exposed peaks around 11–13 m are a plausible first arrangement. A plant requiring 4 m of vertical space cannot fit on a 13 m peak. Lower tree-bearing shelves and exposed rocky crowns are useful differences, not missing decoration.

### B. Make an editable stack of height and material layers

Suggested fields: base relief, terrace phase, terrace strength, rock resistance, soil/sediment, desired wet footprint, intended basin stage, and route corridors. An artist can paint these or edit a generated proposal. A painted heightmap is a valid starting point; it does not have to encode the whole final solid.

Terraces use nonuniform elevation intervals and spatially drifting phase, with sloping and rolling treads. Broad ramps blend between levels. The cross-section should vary along a cliff: thick cap here, broken shoulder there, a sloping shelf opening into the next elevation. Add metre-scale breaks before small surface texture. Equally spaced horizontal bands over every mound recreate the literal stacked-platform problem.

For feature locations with overlapping surfaces, store a few local floor/roof intervals or shape descriptions beside the height layers. Ordinary terrain remains `solid below H(x,z)`. Only those regions expand into additional solid intervals or bounded density operations. This is a practical 2.5D representation, not a commitment to evaluate a general 3D noise field everywhere.

### C. Shape lake sections and drainage before finishing the surface

Represent an irregular lake outline as a warped branched region, with varying width and bays. Define its shoreline relative to an intended water stage, then its shallow margin, deeper bed and spill sill. A height-controlled shoreline can be irregular without every bay requiring a separate tiny bowl node.

Build a catchment graph with receiving basins and descending overflow edges. A periodic world has no compulsory edge outlet. A strictly downhill surface river also cannot complete a cycle and return to its starting height. Its terminal lake and aquifer are part of the closed water system. Several visually distinct lobes may share one hydraulic level; truly perched lakes need separate containment and finite supplies.

Keep the existing finite inventory logic and its separation of perched basins ([`hydrate.rs:415`](../../crates/cubarium-voxel/src/hydrate.rs#L415)). A principal spring and its return lake are a useful first circuit. Other pools can be rain-fed or receive overflow and can shrink. Multiple permanent waterfalls require accounted inflows; the concept art is not permission to invent water. Volume is the sum of actual submerged void space at the chosen stage, not desired shoreline area multiplied by an arbitrary depth.

### D. Erode at useful scales and preserve the composition

Use approximately 0.5 m cells for interactive exploration and 0.25 m for the initial production geology; retain 0.125 m for the final simulation. Erode after establishing irregular shelves and ramps, with harder cap layers and protected critical sills. Refine the result with intermediate-scale detail that respects bed, rim and route masks. Bilinear refinement alone cannot invent the missing shelf vocabulary ([`fields.rs:240`](../../crates/cubarium-voxel/src/terrain_plan/fields.rs#L240)).

After erosion, re-evaluate spill levels and grade required water routes. The old generator also applies its route work after erosion ([`terrarium.rs:1903`](../../crates/cubarium-voxel/src/terrarium.rs#L1903) onward). Protecting every route from all geological change would look artificial; allowing erosion to fill every required outlet would break the water design.

### E. Spend volume work on the visible sections

Voxelize once. Then apply bounded undercuts, arch openings, small halls and occasional connecting roof slabs where the massing provides abutments. A useful first arch spans a few metres and is visibly embedded in substantial rock. It should open a view or route rather than exist as a buried void that only a debug camera finds.

Concentrate operations on cliff bands and selected saddles. Recompute affected surfaces, soil opportunities and support; keep a final global containment/connectivity check. An undercut can connect two formerly separate basins or pierce a perched lake. A column-height flood analysis alone cannot certify the final carved world. The current finishing path already contains relevant final basin and 3D auditing machinery ([`finish.rs:359`](../../crates/cubarium-voxel/src/terrain_plan/finish.rs#L359)).

### F. Provide habitat through geometry

Use actual soil depth, light, moisture and surface orientation. Put sunlit growing room on several elevations, wet shallows along parts of the lake, drier shoulders, and shaded floors where openings admit enough light. Connect these with physically traversable ramps and passages sized for the relevant animal bodies. Use existing walk rules, not an arbitrary attractive line on the plan. Keep some steep or isolated places; not every peak needs to be accessible.

The normal display remains free of analytical overlays. Layer previews, section views, water volumes and route diagnostics belong in explicit development tools. Geometric and physical checks should explain problems without making ecological balance or a fixed decorative plant count the definition of an acceptable landscape.

## 4. Four generator concepts

The timings below are **engineering estimates for an initial CPU implementation**, not benchmarks. They exclude founding and rendering. The stage budgets and measured anchors are in section 6. All four use the shared periodic hybrid architecture.

### 1 — Drowned terrace country

**Camera:** From the shore, the lake disappears around two projecting shoulders. Across it, broad planted ledges climb through irregular cliff bands to a few high crowns. One open arch frames water behind it. From above, the water is a large branching room between connected masses, with a smaller side basin beyond a saddle.

**Construction:** (1) Allocate overlapping broad uplands across the tile and a branched lowland between them. (2) Fit the lowland's shore, bed and sill to the intended lake stage. (3) Apply drifting, uneven shelves and wide ramps through the uplands. (4) Erode soil and softer bands while preserving the main cap geometry. (5) Cut two or three deliberate openings in thick shoulders; finish water containment and growing surfaces.

**Why it has substance:** most of the dry land participates in the massing. The height between shore and summit contains broad usable places, not just a smooth slope. Water occupies the negative space of the composition, rather than puncturing a hill's foot.

**Water and habitat:** one main spring-to-lake circuit first; a distinct side pool with its own bed and supply. Wet margins, middle shelf gardens and dry crowns provide different exposures. Routes around the lake and through a shoulder offer both continuity and spatial variety.

**Cost:** 4–8 s at 512²; 16–40 s at 1024². **Risk:** terracing can become a stack of identical pancakes, or an overly even horseshoe enclosing one pond. Vary shelf phase, shoulder height and bay width; inspect from multiple directions. This is the closest first recovery of the old terrarium's strengths.

### 2 — Folded gorge gardens

**Camera:** A narrow foreground passage opens onto a wide arm of still water. Two substantial ridges turn away from each other, showing steep inner walls, sloping outer gardens and occasional crossings. A higher shelf reveals another water pocket behind the first ridge.

**Construction:** (1) Generate a few curved, branching rock belts with different widths and strengths. (2) Place broad receiving hollows at bends and confluences, rather than an unbroken slot. (3) Give each belt asymmetric shoulders, uneven terraces and saddles. (4) Erode tributary gullies and fit outlets to the catchment graph. (5) Undercut selected ribs and cut one visible passage through a saddle's parent mass.

**Why it has substance:** several connected belts organize the whole world, with changing cross-sections and open water rooms between tighter spaces. This is a landscape of varied sectional widths, not three identical parallel ridges.

**Water and habitat:** the same construction can make shallow lake corridors or deeper-looking fjord inlets within the 16 m height limit. Use one common stage for connected still-water branches; place separate tarns above them. Provide cross-belt ramps, sheltered moist floors and exposed outer slopes.

**Cost:** 5–10 s / 20–50 s. **Risk:** parallel striping, long impassable walls and skinny canals. Introduce branching and major interruptions at the plan stage. A “fjord” describes its visual section here, not a geologically literal kilometre-scale glacial landform.

### 3 — Karst commons

**Camera:** Tall irregular towers rise close enough to overlap in silhouette. Their bases join into low shoulders and marshy commons; water threads between them. Some towers carry a broad planted ledge, while others are exposed rock. A low opening through a thick base reveals the next channel.

**Construction:** (1) Plan a broad shallow wet region and a connected low dry network. (2) Grow clustered tower groups from shared footings, varying widths, heights and spacing. (3) Give the towers resistant crowns and irregular ledges rather than smooth cones. (4) Add only selected undercuts and through-holes, retaining load-bearing side masses. (5) Refine shore shallows, soil pockets and dry crossings before final containment.

**Why it has substance:** towers are grouped into neighborhoods with shared lower terrain. Wet negative space is a designed region. The distinction between low connecting country and high sparse crowns matters more than a large tower count.

**Water and habitat:** broad shallow water yields marsh and shoreline; lower land must remain sufficiently connected for animals that cannot cross open water. Some upper ledges can be inaccessible and colonist-reachable later. Damp floors under roofs need actual light and soil checks, not painted greenery.

**Cost:** 6–12 s / 24–60 s. **Risk:** isolated inaccessible needles, excessive wet area, unsupported caps, and many costly local operations. Cluster features and spatially bin their bounds. At 64 m scale, use a manageable number of substantial groups instead of shrinking dozens of art-reference mountains into unusable spikes.

### 4 — Spillway amphitheatres

**Camera:** A large low lake fills the foreground. Above one bank is a smaller lake with a different outline and a visible spill notch. Around both, broken shelves climb into rock. A stream disappears behind a shoulder and reappears as a short fall; the arrangement is offset and asymmetrical.

**Construction:** (1) Choose two or three basins and their stage ordering. (2) Build enclosing masses and bed profiles to fit each footprint. (3) Place descending spill connections and generous dry routes around them. (4) Terrace and erode the enclosing terrain. (5) Carve a few dry openings outside basin liners, then re-evaluate the complete basin graph and available inventory.

**Why it has substance:** basins occupy different elevations inside a shared mass, producing inhabited middle ground. Broad water surfaces alternate with substantial barriers; they are not tiny serial potholes.

**Water and habitat:** a principal spring can enter the upper basin and eventually reach the return lake. Supply determines whether its fall runs continuously. Raised pools introduce wet shelf habitat, but also the greatest risk of emptying or equalizing after carving. A broken-caldera variant fits an off-centre principal lake and an island cone into the same basin-and-sill construction.

**Cost:** 6–14 s / 24–70 s. **Risk:** hydraulic staging is harder than the geometry. A low breach can drain the entire intended upper lake. Keep separate basin beds and sills explicit; make the first version two levels, not a cascade of many decorative fountains.

## 5. How all six liked Flux directions fit

The reference images establish liked compositions. Their block scale, detached display bases, unlimited distant landscape and abundant waterfalls are not simulation specifications. In the game, terrain continues across both seams and every visible body of water uses finite inventory.

| Flux look | Height/layer construction on the 64 m torus | Local volume work and live-water difficulty | Build order |
|---|---|---|---|
| **1. Stacked masses around a big lake and waterfall** | Drowned terrace country: broad connected shoulders, several uneven shelf elevations, a large branched lake and a high source corridor. | Make a few thick roofs and open arches. Return the spring's flow to the main lake; do not promise the art's waterfall width without enough discharge. | **First.** One large lake, one source, one visible arch, then richer ledges. |
| **2. Valley lake network** | Split a branching lowland into differently sized receiving basins using saddles. Surround it with substantial stepped shoulders. | Use separate levels only where a sealed sill supports them. Otherwise treat connected lobes as one lake. Stream gradients must terminate, including across seams. | **Second.** Reuse the first map's fields; add one independent pool, then a two-level overflow chain. |
| **3. Karst towers in marsh** | Karst commons: clustered steep tower profiles above broad low footings, shallow wet regions and dry connecting shelves. | Bounded wall undercuts and passages; protect roots of towers and retain substantial abutments. Water area can be large with shallow depth. Do not isolate all usable land. | **Fifth.** Follow the shared cliff/arch and wet-margin work; then increase the number of tower groups. |
| **4. Mesas and canyons** | Folded gorge machinery with broad capped regions instead of narrow ribs; subtract winding canyon fields, varied shelf intervals and a dammed receiving basin. | Overhanging cap edges and occasional natural bridges. Preserve the dam sill through erosion and carving; keep accessible routes out of canyon floors. | **Third.** Mostly height/layer work, making it a useful test that the architecture is broader than lake bowls. |
| **5. Broken caldera with island cone** | Spillway amphitheatre variant: warped, incomplete annular mass, off-centre wide basin, asymmetrical terraced inner banks, separate island mass. | Make a controlled notch rather than lowering an arbitrary rim segment. A draining waterfall needs a lower receiver somewhere in the periodic world, not an off-map void. Treat the island's access and colonization separately. | **Sixth.** Reuse proven staged basins; then tune rim breaks and lake/island proportions. |
| **6. Fjords and headlands** | Folded gorge variant: high broad country incised by a branching water footprint, leaving thick peninsulas and hanging side valleys. Add small plateau tarns. | Local headland undercuts; connected inlets share a stage. Multiple falls require actual upstream storage or supply. The torus needs no outer sea. | **Fourth.** Widen and branch the canyon water spaces, then add one perched tarn. |

This is an implementation order based on shared machinery and physical difficulty, not a ranking of Wrysk's taste. The six targets need different spatial arrangements; changing only the seed or color palette would not deliver them.

## 6. What costs time, and what can become interactive

### Existing measurements

I inspected the `a`, `c` and `d` founding-fast traces. Their landform totals remain about 14.3–14.4 s at 512² and 64.4–65.1 s at 1024² despite much larger changes to the rest of preparation. The following table uses the latest `d` records, host `eidolon`, commit `db696a99766a7d03a599140b3eacffd6c038bb4b`. The brief identifies the study as 12 threads. Sources: [512 result](../../runs/founding-fast-d-2026-10-23/512/run/measurement/result.json), [1024 result](../../runs/founding-fast-d-2026-10-23/1024/run/measurement/result.json).

| Trace scope | 512² seconds | 1024² seconds | Reading |
|---|---:|---:|---|
| `prepare_new` | 38.934 | 192.980 | Whole preparation, including founding; not terrain alone. |
| `world_new.landform` | 14.412 | 64.356 | These traces explicitly run **terrarium**. |
| `heightfield`, inclusive | 7.462 | 38.910 | Includes route, overflow and trough children. |
| `heightfield`, exclusive | 5.832 | 28.049 | Mixed height construction/erosion work; not a measured erosion-only timer. |
| `heightfield.trough` | 1.141 | 7.540 | Already included above; eight calls. |
| `finish`, inclusive | 4.880 | 14.571 | Broad cleanup and tagging work, including support. |
| `groves` | 1.159 | 6.505 | Additional landform-stage work. |
| `repair_isolated` | 0.380 | 2.003 | Further repair. |
| `lay_ground` | 0.093 | 0.674 | Ground voxel fill is a small part of the observed total. |
| `arches` + `halls` | about 0.005 | about 0.012 | Existing bounded carving is cheap in these scenes. |

The `terrain_pass` call count is **two** at both sizes. The old code can rebuild through its flood-width alignment loop ([`terrarium.rs:1258`](../../crates/cubarium-voxel/src/terrarium.rs#L1258)). Heightfield, finish and groves together account for roughly 94% / 93% of landform time. Do not add nested timers twice. Do not blame every second on erosion or on voxel allocation. Even making the entire heightfield scope free would leave about 7 s / 25 s of this landform pipeline.

**The rejected new maps are already much faster.** Their existing 512 capture logs report:

| Generator | Outer generation, seeds 1 / 2 | Seed 1: macro / erosion+basins / voxelize+habitat / finish |
|---|---|---|
| Scarp | 3.313 / 3.938 s | 0.456 / 0.169 / 0.150 / 0.511 s |
| Ridge | 3.846 / 4.346 s | 0.372 / 0.261 / 0.151 / 0.517 s |
| Massif | 2.566 / 2.535 s | 0.172 / 0.249 / 0.141 / 0.494 s |
| Crater | 2.541 / 2.500 s | 0.164 / 0.250 / 0.155 / 0.483 s |

Sources: each `art/gen/runs/terrain-{scarp,ridge,massif,crater}-2026-10-23/seed-{1,2}/stderr.log`; for example [scarp seed 1](../../art/gen/runs/terrain-scarp-2026-10-23/seed-1/stderr.log). These logs record an L3-pinned launch, but I did not establish equivalent host/build/thread conditions to the founding-fast study. The inner stage logs also do not sum to the outer generation scope. They are useful measured anchors, not a controlled speedup comparison.

The practical opportunity is to add better macro composition and sectional geometry to this faster path. There is no need to accept sparse hills as the price of speed.

### Proposed hybrid stage budgets

These are deliberately broad **unmeasured CPU budgets for the first Drowned terrace country implementation**, under comparable release-build conditions. They are not inferred GPU speedups. Complexity and validation costs will vary by concept.

| Stage | 512² estimate | 1024² estimate | Preview/cache strategy |
|---|---:|---:|---|
| Editable macro heights, terraces, masks and basin graph | 0.2–0.7 s | 0.8–3 s | Cache upstream layers; spatially bin bounded features. |
| Coarse erosion, sediment and initial basin analysis | 0.3–1.0 s | 1.2–5 s | Preview at 0.5 m, production geology initially 0.25 m. |
| Refinement, shore/sill fitting and route grading | 0.3–0.8 s | 1–4 s | Recompute changed layers; retain physical dimensions. |
| Dense fill plus bounded 3D features | 0.3–1.0 s | 1–5 s | Expand to voxels once; process selected feature bounds. |
| Finish, actual containment, surface/route checks | 1.0–2.0 s | 4–10 s | Local updates where valid, one final global check. |
| Integration and unclassified overhead allowance | 1.9–2.5 s | 8–13 s | Outer and inner timers must explain this allowance. |
| **Total planning envelope** | **4–8 s** | **16–40 s** | Excludes founding and rendering. |

The concept totals above add room for denser features or more basin stages. At 1024², four times the horizontal samples is only the starting scaling assumption: sort-heavy analysis and feature counts can worsen it. Spatial binning matters because the current field sampler visits feature lists at every sample ([`fields.rs:129`](../../crates/cubarium-voxel/src/terrain_plan/fields.rs#L129), [`fields.rs:214`](../../crates/cubarium-voxel/src/terrain_plan/fields.rs#L214)). Simply adding many nodes while quadrupling sample count could exceed these budgets.

### Speed plan, in order

1. **Make the editable height/layer preview independent of founding.** First aim for a useful subsecond macro preview, with erosion as a separately timed refinement. This is an interaction target, not a measured product result. An artist should be able to move a shoulder or widen a lake without seeding every organism.
2. **Avoid replaying unchanged geology.** Cache the pre-channel eroded fields; a channel-width adjustment should rebuild dependent routing and volume work, not necessarily recompute the same upstream terrain. Verify dependencies before reusing a cache. A changed basin sill may invalidate drainage well beyond its local edit.
3. **Keep whole-volume passes few.** The old finish calls cleanup with an upper iteration bound of 32 ([`terrarium.rs:3446`](../../crates/cubarium-voxel/src/terrarium.rs#L3446)); this is not evidence that every run uses all 32. Measure actual iterations and fuse compatible tagging/material passes. The newer path is a better starting point than carrying this work forward wholesale.
4. **Profile before porting erosion.** Current erosion includes height ordering and upstream flow/load dependencies ([`erosion.rs:73`](../../crates/cubarium-voxel/src/erosion.rs#L73)). These are not an ordinary independent pixel shader. GPU-friendly first candidates are noise and shape rasterization, masked local filters, normal generation and local sediment stencils. Priority floods, graph connectivity and route decisions can remain CPU work initially.
5. **If GPU refinement pays, keep fields resident across operations and read back once.** Compare total time including transfers and basin checks. A shader implementation of erosion may change numerical behavior; it needs measured conservation and seed reproducibility properties, not an assumption of bitwise identity with the CPU.
6. **Scale the country, not the size of every feature.** At 1024², add neighborhoods and catchments while retaining useful metre-scale ledges, ramps and animal clearances. A doubled copy of every 512 feature, or four identical motifs in a grid, loses the intended local richness.

## 7. The headless sketches

I made four small NumPy/Pillow geometry studies, with periodic analytic fields at 0.25 m sampling in a 64×16×64 m domain. They contain bounded volumetric openings, rendered with a simple CPU ray caster. Each image shows an oblique view and a plan. The cut tile edges are section faces for display, not intended world boundaries.

| Sketch | What it tests | What remains visibly wrong or unproved |
|---|---|---|
| [01 — Drowned terrace country](../../art/gen/runs/terrain-creative-2026-10-23/astra/01-drowned-terrace-country.png) | A large lake between broad connected upper masses; a second wet region. | Shelf bands are too regular and the broad upper surfaces need more local character. |
| [02 — Folded gorge gardens](../../art/gen/runs/terrain-creative-2026-10-23/astra/02-folded-gorge-gardens.png) | Long sectional walls interrupted by broad receiving water. | Ribs are too parallel; branching and varying cross-sections are essential next changes. |
| [03 — Karst commons](../../art/gen/runs/terrain-creative-2026-10-23/astra/03-karst-commons.png) | Steep tower groups above low footings and broad wet space. | Towers are too rounded/repetitive; dry connectivity and usable ledges are unvalidated. |
| [04 — Spillway amphitheatres](../../art/gen/runs/terrain-creative-2026-10-23/astra/04-spillway-amphitheatres.png) | Large low water with an elevated pocket inside a shared mass. | The raised water is prescribed; no hydraulic connection or stable containment is established. |

These are geometry sketches, not game captures or polished concept art. There is no erosion, vegetation, live flow, walkability check or support validation. Water is drawn at specified levels. The sketches do **not** prove that the art direction or the physics has been solved. The Flux sheets remain the stronger visual targets.

The final recorded field-and-volume construction took about 0.05–0.10 s per sketch; rendering and file writing brought each to about 0.9–1.25 s on this execution host. That demonstrates the cheapness of this deliberately simplified preview only. It does not predict Rust generation time. Wet plan fractions are approximately 21%, 21%, 42% and 24%, respectively, measured from these prescribed fields; they are not validated lake volumes or target quotas.

Reproducible source: [prototype.py](../../art/gen/runs/terrain-creative-2026-10-23/astra/prototype.py). Measurements: [sketch-metrics.json](../../art/gen/runs/terrain-creative-2026-10-23/astra/sketch-metrics.json). The script runs headlessly and overwrites these same study outputs. No simulation or new game capture was launched.

## 8. Six concept-art prompts

These are references for Wrysk to judge. Each prompt is usable as a still-image brief for Flux, GPT-image or Flow. If using Flow for a moving reference, add a slow camera drift while keeping terrain and water levels stable. Do not treat an image model's apparent hydraulic arrangement as evidence it can be simulated.

**1 — Stacked country / first build.** A free-camera view across a small alien ecosystem, a 64 metre square neighborhood with rock crowns about 12 metres high, smooth-shaded chunky voxel geometry. A large irregular teal lake winds between substantial connected purple rock masses. Uneven broad planted ledges rise through broken cliff bands; shelf heights and widths vary, their surfaces roll and slope into ramps. One thick natural arch frames a distant arm of the lake. A narrow waterfall falls from a high spring corridor into the lake. Dense cyan vegetation occupies moist shelves, with exposed crowns and quiet rocky gaps. Three-quarter camera at about 30 degrees above the horizon, clear readable depth, soft violet-pink sky and red dwarf light. Terrain continues beyond the frame. No UI, labels, buildings, floating islands, regular stacked platforms or pixel-art rendering.

**2 — Valley lake network.** A playable alien valley landscape seen from a high three-quarter game camera, smooth-shaded voxel terrain at garden scale, about 64 metres across and 12 metres of relief. Three lakes have clearly different sizes and irregular branching outlines; the largest dominates the foreground. A smaller raised lake spills through a narrow rocky notch into a winding channel toward the lower water. Thick terraced shoulders and an uneven ridge with saddles separate the basins. Cliffs meet parts of the shore while other banks flatten into reed beds and sandy shallows. Continuous sloping land routes connect the middle shelves. Purple-indigo stone, teal plants, scattered pink flowers, soft red dwarf daylight. No tiny repeated circular ponds, equal stair steps, UI or detached display plinth.

**3 — Karst commons.** A low oblique game-camera view through a compact alien karst marsh, smooth shaded chunky voxel rock, tallest crowns 10–13 metres above the base. Irregular steep towers gather in close groups above broad shared footings; their heights and thicknesses vary. A wide shallow teal lake and reed-filled channels wind between dry low shelves, sandbars and occasional natural crossings. A thick tower base has a visible open arch, and another carries a deep irregular planted ledge. Cyan plants cling where soil can collect, exposed upper rock remains readable. The foreground includes both water and a usable dry route into the scene. Soft violet-pink sky, clear lighting. No uniform forest of needles, scattered cones on an empty plain, floating caps or UI.

**4 — Mesa and canyon gardens.** A three-quarter view into a compact alien mesa landscape with about 12 metres of vertical relief, rendered as smooth-shaded voxel terrain. Broad rock caps stand at several uneven heights above winding canyons. Their tops slope gently and contain gullies, low crowns and soil gardens. Thick layered cliff bands break into projecting shelves and occasional overhangs; one substantial natural bridge crosses a narrow side gorge. A river widens into a large irregular lake behind a natural rock sill. Accessible ramps turn around shoulders into the canyon floor, wet vegetation follows the water, upper shelves are drier. Purple and muted rust rock with teal vegetation and sparse pink flowers under soft red dwarf daylight. No perfectly level repeating tiers, kilometre-scale mountains, isolated display base or text.

**5 — Broken caldera.** A free-camera landscape view of a compact broken volcanic caldera in an alien voxel ecosystem, 64 metres across, uneven rim peaks below a 14 metre height envelope. A broad off-centre lake fills much of the interior, with a small asymmetrical island cone. The rim is thick connected country: irregular inner terraces, sloping soil shelves, gullies, exposed crowns and a few deep rock recesses. One controlled breach carries water through a short gorge to a visible lower receiving pool; elsewhere the lake shore remains intact. Teal wetland plants gather on shallow margins, cyan shrubs occupy middle ledges, violet-indigo cliffs remain visible. Soft pink sky and warm red dwarf light. No perfect circular doughnut, tiny crater puddle, flat empty exterior, unsupported waterfall into space or UI.

**6 — Fjords and headlands.** A free-camera view looking along branching still-water inlets through a small alien ecosystem, about 64 metres of local landscape and 12 metres of relief, smooth-shaded chunky voxels. Substantial curved headlands project into broad teal water, with steep indented walls and deep planted shelves. High rolling plateaus contain a small tarn and a hanging valley; one modest waterfall reaches the main inlet. Some shoulders slope down into accessible shores while other faces remain sheer. A nearby undercut frames water beyond it. The water branches around thick land masses and continues out of frame, with no visible map edge or outer ocean required. Purple rock, cyan foliage, sparse luminous pink flowers, clear soft red dwarf lighting. No parallel canals, thin walls, identical headlands, UI or labels.

## 9. First buildable step and evidence worth seeing

**Build one editable layered prototype of Drowned terrace country before implementing four new map modes.** Its minimal representation is a periodic broad-mass field, irregular lake footprint with a bed/sill profile, terrace phase and resistance layers, ramp corridors, and a short list of local roof/opening operations. Feed that into the existing coarse-field/refinement and finishing machinery where possible. The first result needs one large lake, substantial connected intermediate shelves, one visible arch and one source-to-return route. A hand-edited starting heightmap is entirely acceptable.

The first proof is a bare 512² world at two seeds, viewed from four oblique directions, a low shore camera and above. Compare against Flux 1 and the old terrarium with comparable framing. The water should read as a place to move around, the mid-level land should read as places to occupy, and the arch should remain visibly embedded in a mass. Then populate the same worlds to see whether soil, light and moisture create the expected habitats. Planting must not be needed to disguise the landform.

In parallel, inspect a section through the roof, actual basin capacities and spill levels after carving, the finite water inventory, physical routes for relevant body sizes, and views centered across both torus seams. A short water run can reveal immediate leakage or equalization; it cannot establish long-term ecological stability. Record macro, erosion, refinement, volume, finish and founding separately so visual iteration does not inherit an unexplained total timer.

Next, reshape the same editable layers into Flux 2 and Flux 4. If they need unrelated generators or only look good from one view, the representation is still too narrow. Once that works, move to 1024² with additional neighborhoods at the same physical feature scale, then add the more demanding staged-water and karst variants in the order above.

The first decision for Wrysk is whether the actual bare geometry has recovered the liked spatial richness. The code architecture, GPU investment and final preset names can follow that evidence.
