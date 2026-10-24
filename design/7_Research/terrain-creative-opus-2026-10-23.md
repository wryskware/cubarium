---
design_status: exploration
last_reviewed: 2026-10-23
decision_refs: []
---

# Terrain creative pass (Opus): compose first, stack slabs, carve only what needs 3D

TERRAIN-CREATIVE brief, Opus pass, 2026-10-23. This doc is research, proposals and throwaway
prototypes. It decides nothing, and the look is Wrysk's. It was written without reading Astra's
parallel pass. Wrysk's late input (heightfield-first is fine, keep the terrarium's features, the six
Flux 3 maps are the target looks) is folded in, mainly in sections 3 and 4.

**In one paragraph.** The four new map types read flat because of their numbers, not their noise.
Every new map is a 2.5 m plain carrying ±0.15 m of noise. Three to ten smooth, round bumps sit on it,
and the lake is the dip of one more round bump, set to fill only a little below the plain. That lake
covers 0.4–1 % of the world and averages about 2 voxels deep. The terrarium is interesting for
different reasons: tall massing over most of the area, terraces quantized into cliffs, built 3D
parts (shelves, halls, arches, spires), and a water table raised until it floods the low ground. I
propose one hybrid architecture with four stages:

1. **Compose:** place a few big elements per map type.
2. **Stack:** build them as a fast layered 2.5D field (GPU-able, editable live).
3. **Water:** choose the water table by area share, and fill hollows to their spill.
4. **Carve:** do in voxels only what a heightfield can't hold.

Numpy prototypes of all six Flux looks come out of this in under a second of generation each (at
256², single-threaded). Build order: stacked masses first (the terrarium's direct heir), then karst,
caldera, mesas, fjords. The valley-lake chain comes last because it needs lakes at different levels.

All prototype images: `/home/wrysk/wryskware/cubarium/art/gen/runs/terrain-creative-2026-10-23/opus/`
(start with `overview.png`). The renderer reproduces the shipped massif closely
(`c0-shipped-massif-approx-sheet.png` against `art/gen/runs/terrain-massif-2026-10-23/seed-1/bare-sheet.png`).
That makes the prototype comparisons fair. The renders are not look proposals: no plants, flat
colours, and green marks only "gentle ground above water".

---

## 1. Diagnosis: why the four maps read flat, sparse and dull

### What the camera sees

In every still of scarp, ridge, massif and crater (`art/gen/runs/terrain-{scarp,ridge,massif,crater}-2026-10-23/seed-*/`):

- most of the frame is one level, purple, contour-lined plain;
- one to three smooth mounds rise from it, with concentric terraces from voxel steps on a smooth cone;
- a pale round pond sits in its own bowl of contour rings;
- in the populated sheets, plants line rims and the pond edge and leave the plain bare.

The base sheets (`terrain-plan-2026-10-23`) are the same thing with two bell-shaped hills.

### Measured

From the maps' own timing logs (`art/gen/runs/terrain-*-2026-10-23/timing/seed-*.log`), at 512² (262,144 columns, 4,096 m²):

| Map | Lake columns (share of world) | Lake volume | Mean depth | Erosion moved |
|---|---|---|---|---|
| scarp s1 | 1,119 (0.43 %) | 4.4 m³ | 0.25 m | 8.5 m³ |
| ridge s1 | 1,775 + 869 (1.0 %) | 9.1 + 3.4 m³ | 0.30 m | 13.2 m³ |
| massif s1 | 1,233 (0.47 %) | 4.5 m³ | 0.23 m (≈2 voxels) | 7.4 m³ |
| crater s1 | 7,701 + 1,987 (3.7 %) | 69 + 15 m³ | 0.55 m | 13.0 m³ |

Erosion moved 7–13 m³ over 4,096 m², about 2–3 mm of material on average, so it shaped nothing.
I rebuilt the massif defaults in numpy (kernel sum plus its noise, `src/baseline.py`). In that rebuild:

- **61 %** of the area lies within ±0.25 m of the commonest height;
- **3 %** stands above 6 m;
- **0 %** is steeper than 63°;
- water covers 1 %.

### Causes in the pipeline

1. **The relief between features is about one voxel.** The shared plain is `base_m: 2.5`
   (`terrain_plan/mod.rs:106`, the same in `massif.rs:66`). The noise on it is `broad_m: 0.15` and
   `ridged_m: 0.08` at a 16 m wavelength (`terrain_plan/fields.rs:52-53`); the study configs raise
   this only to 0.2 / 0.1 m. Wherever no feature reaches, the ground is a table.
2. **Features are smooth compact bumps, so they can't make cliffs.** Every node and curve adds
   `relief × Wendland C2 kernel` (`fields.rs:73-76`, summed at `fields.rs:149-176`). A C2 kernel is
   a bell: its slope is zero at the centre and the edge, and it reaches half height at about 0.31 of
   its radius. A massif summit of radius 10 m is a 5 m bell roughly 6 m across at half height.
   Nothing in the sum can make a vertical face, a ledge or a stacked storey. The "terraces" in the
   stills are just voxel steps on a smooth slope.
3. **The features cover too little of the world.** The massif's common uplift has a 24 m support
   but only 2 m of relief (`massif.rs:69-70`); above 0.5 m it covers about 8 % of the world. Summits
   and shoulders sit inside that same patch. Elsewhere the world is plain.
4. **The lake is the level set of one round dip, filled only a little.** The massif lake is two
   overlapping dips, 9 m and 6 m support, 1.5 m and 0.5 m deep below a 2.5 m plain
   (`massif.rs:96-98`), with water set at 1.75 m. Water stands only where the dip goes deeper than
   0.75 m below the plain, which is inside about 0.3 of the radius. The result is a round pond about
   6–7 m across in a 64 m world. A radial kernel's level set is a circle whatever the warp (0.5–0.6 m
   against a 3 m pond). That gives Wrysk's "uniform circular depressions, SO tiny".
5. **The tests forbid what the terrarium relies on.** The finished-surface tests reject any
   shoulder-sized patch on the upper flanks that is planar to within one voxel
   (`ridge.rs:571-712`, the residual assert at `ridge.rs:707`; `massif.rs:591`, `crater.rs:851`).
   That rule came from the "flat back" complaint, but it also rejects broad terrace treads. A type
   that terraces like the terrarium would fail it. Smooth bells pass.
6. **Erosion is a token gesture.** The plan pipeline runs eight `erode_sheet` iterations on a
   0.25 m grid (`mod.rs:226`, `finish.rs:155`). Small bells have tiny drainage areas, so stream
   power has almost nothing to cut.
7. **The plants are sparse because the habitat is.** A uniform dry plain has no shade, no ledges,
   no wet margins and no soil gradient. The ecology does what it should and settles on rims and the
   pond edge.

### What the terrarium does that they don't

All from `crates/cubarium-voxel/src/terrarium.rs`, module doc `:1-50` and presets `:555-600`:

- **Massing everywhere.** The crest stands 2.5–12.5 m above the foot along the whole ring
  (`crest_m`, `:563`), with spires to 13–14.5 m (`:596`). Tall ground is the rule, not the exception.
- **Terraces quantized into cliffs.** Storeys are 2.75–3.5 m. Each riser takes only 2–30 % of its
  storey (`:568-573`), so most risers are near-vertical cliffs. Storey height, level offset and tread
  slope all drift along the ring, so no two levels share one height (the fix for Wrysk's "layer
  cake" complaint).
- **Built 3D parts.** Shelves carry a level forward, halls are opened under them, arches span
  saddles, and the finish removes anything unsupported.
- **Big water.** The lake is graded into a yard at the massif's foot, and the water table is raised
  until the lowland's low ground floods. Shorelines then follow the terrain's own contours, which
  makes them big and irregular.
- **Erosion after design.** 100 iterations of the full solver (`recipe.rs:236-237`) over the
  designed heightfield move real talus and cut real channels.

**A counterexample I built on the way** (`c1-lake-district-s1-sheet.png`). A straight
Minecraft-style noise router (continentalness, ruggedness and peaks-and-valleys fields → splines →
terraces) gives the right numbers: 14 % flat, 27 % above 6 m, 30 % cliff, 20 % water. But it looks
busy and uniform, like a layer cake. At 64 m the world holds about one wavelength of its broadest
field, so noise can't compose a scene. **Composition has to be authored, and noise is detail.** That
is the core of the proposal below.

---

## 2. How other games and tools do it

| Source | Technique | Good at | What transfers to a 512² voxel torus with live water |
|---|---|---|---|
| **Minecraft 1.18+**: noise router [1][2][3][4] | 2D fields: continentalness (sea vs land), erosion (rugged vs flat), peaks-and-valleys (from weirdness, `1-\|3\|w\|-2\|`). Splines map them to a height offset and a vertical stretch factor. A 3D density (y gradient + 3D noise) decides solid vs air, which gives overhangs. Cheese, spaghetti and noodle noise caves plus carvers. Aquifers: 16×12×16 cells, each with its own local fluid level or dry, chosen by noise against the surface; *barrier* stone wherever neighbouring cells disagree, which makes lakes inside mountains at their own level. | Endless variety, overhangs, and underground water at many levels without simulation. | **Splines as remaps** (our terrace and layer laws are splines). **3D density only in a band around cliffs** for overhangs. **Aquifer cells with barriers** are the cleanest pattern for perched lakes: each bowl has its own level and is sealed by rock. Doesn't transfer: field-driven composition at our scale (see the counterexample in §1). |
| **Dwarf Fortress** [5][6][7] | World-scale fields (elevation, rainfall, temperature, drainage, volcanism, savagery). Biomes come from their combination: high rainfall with low drainage makes a swamp. Rivers are traced from the mountains down to the sea or a lake, wearing the mountains as they go. `EROSION_CYCLE_COUNT` decides how jagged peaks stay, and orographic rain makes rain shadows. Then each embark tile becomes a local map with geology layers and caverns. | Plausible drainage and biome logic, plus two scales: a world plan and a local build. | **Two scales**: a coarse plan, then a local build (our Compose → Stack). **Rivers first, then carve**. **Habitat from fields** (wetness, shade, drainage) rather than painting it. **Stacked geology layers** become our layer table. |
| **Veloren worldsim** [8][9] | Noise inputs, then uplift + fluvial erosion (after Cordonnier et al. 2016 [10]). From the project's own postmortem: nobody has made river networks that fit the terrain "with pure noise". | Dendritic valleys and rivers that agree with the terrain. | **Uplift + stream power on a coarse grid** for canyon, fjord and valley looks. The Braun–Willett implicit solver [11] is O(n) per step. My pure-Python 64²–128² runs take seconds; in Rust they would take milliseconds. |
| **WFC** (Gumin [12]); **Bad North / Townscaper** (Stålberg [13][14]) | Constraint propagation over hand-made tiles with adjacency rules. Bad North's islands are WFC over stacked tiles: storeys, cliffs, stairs. | Local coherence of authored pieces; a diorama feel; seamless periodic boundaries if you solve on a torus. | **As a coarse composer**, not a surface: a 16×16 torus grid of ~4 m macro cells. Tiles are *storey level + edge type* (cliff, ramp, shore). WFC can't guarantee drainage or one connected walk graph, and it can hit contradictions. Those checks, or a path-first seed (lay a ramp spanning tree and the drainage tree before the solve), stay our work. This is Wrysk's "coarse WFC builder, then erosion" idea placed as an alternative Compose stage. |
| **Vintage Story** [15] | Each landform is a 1D table of (height, % solid) knots compared against 3D noise. A jump in height with no change in density makes a cliff; a density change over a tiny height makes a flat beach. | Terraced cliffs and overhang-ish ledges from a compact, authorable table. | **The layer table**: per region, a short list of (height, hard/soft, thickness). It is easy for Wrysk to read and edit. |
| **World Creator / Gaea / GPU heightfield tools** [16][17][18] | Node graphs of 2D operators (noise, stamps, terrace, erode) run on the GPU. Gaea's Erosion_2 runs entirely on the GPU, and Gaea says a 512² preview keeps "essential parity" with 4K–8K builds. GPU hydraulic erosion goes back to Mei et al. 2007 [19]. That paper uses **virtual pipes, the same water model Cubarium runs live**, refined by Jákó & Tóth [20] and Št'ava et al. [21]. Stream power can now be authored interactively too (Schott et al. 2023 [22]). | Real-time editing of heightfields up to 4K–8K. | Why they are fast: per-texel parallel kernels, 2D only, low-resolution preview with parity, and a cached graph so an edit reruns only what follows it. They also skip the voxel volume, the habitat checks and founding. **Our Compose + Stack + Water stages are exactly that kind of work.** |
| **Arches / implicit 3D terrain** (Peytavie et al. 2009 [23]; Paris et al. 2019 [24]) | Arches stores layered material stacks per column. Paris et al. place implicit primitives over a heightfield for arches, overhangs, slot canyons and karst caves. | Overhangs and arches with a heightfield still doing most of the work. | **The slab stack** (§3) is a minimal Arches: per column, ground plus a few overhanging slabs. **Primitive 3D features** (arch, hall, notch, slot) are placed by local frames on top. |
| **Drainage-first generation** (Génevaux et al. 2013 [25]) | Build a river network first, then fit terrain patches around it. | Rivers that are guaranteed to make sense. | For the valley-lake and canyon looks: lay the lake chain and the river graph first, then raise ground between them. |
| **No Man's Sky** [26][27] | Voxel-density planets generated continuously, then polygonized (McKendrick, GDC 2017); Murray's talk covers noise maths. | Scale and continuity. | Little directly: our world is small and finite. |
| **Atlas-MapGenerator** [28] (glance only) | C++ with FastNoiseLite; biomes from temperature, humidity and height. | Quick fantasy maps. | Nothing new for us. |

---

## 3. Architecture: Compose → Stack → Water → Carve (hybrid, per Wrysk's late input)

### The four stages

```
A. Compose: element list in metres                   (ms; editable live)
B. Stack:   layered 2.5D fields at 0.25 m or 0.125 m (ms to <1 s; GPU-able; editable live)
C. Water:   table by area share, fill-to-spill       (~0.1 s)
D. Carve:   voxels, only what 2.5D can't hold        (~2–3 s at 512², most of it existing finish code)
→ hydrate + founding, as today
```

**A. Compose: a recipe per map type places a handful of named elements** on the torus, in metres:

- masses: footprint SDF, storey count, storey heights;
- basins: shape, depth, and table-joined or perched;
- towers (Poisson-placed, clustered);
- rims, ridges, troughs, canyons (curves with width and depth profiles);
- springs and their target lake;
- arch, hall and shelf frames.

There are three or four big elements per 64 m and more at 1024². Elements keep their own local
frames, so nothing depends on a strip or a camera. A coarse WFC grid (§2) is an optional alternative
composer.

**B. Stack: per column, a ground height plus up to K overhanging slabs** (bottom and top), K ≈ 3.
The operators are:

- **storey stacking with insets**: each storey's footprint is the one below stepped back by an
  inset field, where 0 gives a flush multi-storey cliff, 2–3 m a broad ledge, and a negative value a
  lip that overhangs;
- **the terrarium terrace law** (storey, phase, riser and tread drift) moved off the strip into
  2D fields;
- **the layer table** (hard caps make cliffs and treads, soft beds make talus, with varying
  thickness and gentle dip);
- **towers** built as tapered, noisy cross-sections;
- **troughs and canyons** as distance-to-curve profiles (U or V);
- **warp and detail noise**.

Optional erosion runs here, on 2D only and masked by hardness so cliffs survive (§3.3).

**C. Water.**

- The shared water table is chosen by **area share** (for example 20 % of the world under water)
  instead of being a fixed metre value. The lowland's own contours then make the shoreline: big,
  irregular, with bays and islands. This is the terrarium's raised-table trick, generalized.
- A priority flood from the table (Barnes et al. [29]) finds every hollow's spill level. That is the
  list of possible perched lakes and tarns.
- The spring course runs from a top storey over a riser, so the fall is placed by design.
- Rivers follow flow accumulation over the filled surface.

**D. Carve: voxels, only for what B can't hold.**

- span fill from the stacks;
- undercuts in chosen soft beds where mass continues above (alcoves and lips; thin fins undercut
  from both sides open into arches by themselves);
- thick anchored arch slabs with a curved soffit;
- the terrarium's halls, oriented by each element's frame;
- leaning towers, waterline notches and slot canyons;
- then the existing tidy, unsupported-removal and soil passes.

The prototypes' `sculpt3d` does the undercut part in about 20 lines.

### What B gives that a single heightfield can't

Overhang lips, arches, halls and leaning towers all need either a second span per column or the
voxel stage. Keeping K small (ground plus about 3 slabs) keeps every operator a 2D array operation,
so it can run on the GPU and stay interactive. Anything rarer goes to D.

### 3.3 Why ours takes 14–64 s, and how to make it fast

All figures below are measured, from the founding trace at the FF-C commit
(`runs/founding-fast-c-2026-10-23/{512,1024}/run/measurement/result.json`).

`world_new.landform.terrarium` takes **14.4 s at 512² and 64.4 s at 1024²**:

| Part | 512² | 1024² | What it is |
|---|---|---|---|
| `heightfield` (exclusive time, 2 calls) | 5.8 s | 28.1 s | Mainly 100 iterations of the serial erosion solver (`terrarium.rs:1964`). Each iteration runs a heap priority flood and sorts every column (`erosion.rs:101-115`). |
| `finish` (2 calls) | 4.7 s | 13.8 s | Tidy, unsupported removal and soil over the dense volume |
| `trough` (8 calls) | 1.1 s | 7.6 s | |
| `groves` | 1.2 s | 6.6 s | |

`terrain_pass` runs **twice**: when the creek width needs re-aligning, the whole pass is rebuilt from
scratch (`terrarium.rs:1286-1299`). So about half the terrarium's time is a replay.

Two more measured facts:

- The four rejected `terrain_plan` types take only **1.1–1.5 s** of geometry at 512² (their logs).
  Their problem is the look, not speed.
- Terrain is not most of the wait. At FF-C, `prepare_new` took 53 s at 512² and 267 s at 1024²;
  FF-D cut founding to 38.9 s and 193 s.

How the proposed stages compare:

| Stage | Prototype (numpy, single thread, 256²) | Estimate in Rust at 512² (unmeasured) |
|---|---|---|
| A + B + C (+ the undercut part of D) | 0.1–0.6 s per look (timed end to end, minus rendering) | 20–100 ms on a few threads; GPU makes the live preview trivial |
| Erosion | | GPU pipe model at 256², a few hundred iterations: well under a second [19][20] |
| Braun–Willett stream power at 64–128² | seconds | milliseconds |
| D: span fill + undercut + existing finish | | about 2–3 s (one finish pass, about half the measured 4.7 s for two) |

**Total geometry: about 3–4 s at 512² and 12–16 s at 1024²**, against 14 s and 64 s today.
These are estimates and need a measured first package.

**Real-time editing, the World Creator part.** Run A–C on 256² in a Godot panel with sliders (masses,
storeys, ledge width, tower count, water %, seed), previewed by the existing wgpu renderer from the
2.5D fields. A **commit** button then runs D plus founding. That splits a ~50 ms edit loop from a
roughly 40 s commit. GPU compute isn't required for A–C at 256²; it pays off for erosion previews.

---

## 4. The six target looks (Flux 3), one architecture

Wrysk's targets are in `art/gen/runs/terrain-concepts-2026-10-23/flux3/`, `sheet-p1.png` …
`sheet-p6.png`. What the six share:

- tall relief over most of the map;
- stepped ledges and cliffs;
- 20–50 % water with irregular shores;
- vegetation on every gentle surface;
- waterfalls.

They are drawn as floating islands with a map edge. **Our world wraps, so each look must continue
past every edge.** One composition per 64 m repeats across the seams. Distance haze hides the twin
at 512², and 1024² fits two to four compositions.

The prototype readouts below are the same four numbers everywhere:

- **flat**: within ±0.25 m of the commonest height;
- **>6 m**: share of area above 6 m;
- **cliff**: share steeper than 63°;
- **water**: share under water.

They describe the result and are not proposed gates. Lake floors and mesa tops count as "flat",
so read "flat" with the picture. The shipped massif reads 61 / 3 / 0 / 1 %.

### Look 1: stacked rock masses round a big lake, with a waterfall

`look1-stacked-masses-s1-sheet.png` (22 / 43 / 16 / 20 %) and `-s2-sheet.png` (26 / 37 / 13 / 20 %).

**Pipeline**

- A: an irregular lake basin plus five masses round it (12–16 m footprints, 2–4 storeys of
  1.6–3.6 m each, so no shared storey height).
- B: storey stacking with insets that wander from flush cliffs to 2–3 m ledges, plus lips where the
  inset goes negative. Two spires on the tallest masses.
- C: the table rises to flood 20 % of the world, which takes in the lowland's low ground. The spring
  sits on the tallest mass's top storey; its course crosses a riser and falls into the lake.
- D: soft-bed undercuts, an arch slab between the two tallest masses, halls.

**What the camera sees:** chunky purple masses of three to five unequal storeys crowding a winding
lake, with broad green ledges on some sides and sheer multi-storey faces on others, a fall dropping
from a high shelf into the water, and ponds caught between the masses' feet.

**Why it isn't flat:** more than a third of the world stands above 6 m, and every mass is a stack
of cliffs and ledges.

**Water and habitat**

- One table lake joined to the aquifer, with one spring: this is **today's hydrology**.
- Ledges give shade and sun contrast, cliff feet collect talus and soil, and there are wet margins.
- Each mass needs at least one ramp route up (a high-inset riser), checked by the walk graph.

**Hard parts**

- **Arches must be thick and anchored.** The prototype's thin straight bridge reads man-made.
- Lips need unsupported-removal rules that keep them.
- Ramps have to be designed, not hoped for.

**Cost:** cheapest of the six. **Risk:** low. It is the terrarium's vocabulary on a torus, and
`terrarium.rs`' halls, arches, creek and tidy code can be lifted into element frames.

### Look 2: a chain of valley lakes at different levels

`look2-valley-lakes-s1-sheet.png` (11 / 26 / 19 / 27 %).

**Pipeline**

- B: broad terraced valley floors with hollows on the treads.
- A: a winding ridge with saddles, a cliff side and a gentle side, and one big basin below the
  table.
- C: fill-to-spill puts every hollow at its own level. Rivers run along flow accumulation on the
  filled surface.

**What the camera sees:** a big lake against a ridge cliff, smaller lakes stepped up the valley
floor, short falls between steps, and terraces between waters.

**Hard parts**

- **Lakes at different levels are perched lakes.** Today `hydrate` fills to one datum, and the
  terrarium installs one spring cell and one lake datum (`terrarium.rs:1365-1370`).
  Keeping perched lakes alive needs a sealed rock bowl (Minecraft's "barrier" pattern), finite
  storage, and spill-to-spill routing in the live sim. That is the multi-basin hydrology package.
- More water edges also mean more walk-graph work.

**Cost:** geometry is cheap; the hydrology is not. **Risk:** high. **Build last.**

### Look 3: karst tower country in a marsh

`look3-karst-s1-sheet.png` (40 / 21 / 16 / 54 %, 35 towers).

**Pipeline**

- B: a shallow marsh floor around the table.
- A: towers from a clustered Poisson process, 7 m minimum spacing. Each is 1.2–3.2 m in radius, with
  a heavy-tailed height of 4.5–15.5 m.
- D: towers are built straight into voxels: taper, 40 % lean, a few bedding ledges, a jagged crown,
  and a notch at the waterline.
- Low plinth saddles join close towers inside clusters.

**What the camera sees:** dozens of steep towers of very different heights rising from bright
shallows, some leaning, notched at the waterline, with green islands and channels between them.

**Water and habitat**

- One table, about 50 % water: today's hydrology, but a large live-water area.
- Tower tops are isolated high habitat, which suits roosting flyers.
- Ground animals need the plinths and shallow fords, checked by the walk graph.

**Hard parts**

- Walkability.
- Plants on vertical walls: only the latticevine tiles walls today.
- The cost of a large shallow lake in the water sim.

**Risk:** medium. It is very different from Look 1, which makes it a good second test of the
architecture.

### Look 4: mesas and canyons

`look4-mesa-canyon-s1-sheet.png` (43 / 87 / 24 / 13 %; mesa tops count as flat).

**Pipeline**

- A + B: uplift plus Braun–Willett stream power on a 64² coarse grid drains to two lake sinks.
- The surface is clipped at two cap-rock levels: high caps on mesa blobs, and a 6 m bench elsewhere.
  So mesas and buttes stand on a bench, and canyons cut both.
- The layer table (hard beds 1.3–3.2 m make cliff + tread, soft beds make talus) gives the stepped
  walls.
- D: alcoves under hard caps; slot canyons where a canyon is narrower than about 1 m.

**What the camera sees:** flat-topped mesas and buttes in two tiers, cliff bands of uneven
thickness, canyon floors opening into lakes.

**Hard parts**

- **The canyon rivers didn't read in the prototype.** They need springs and the creek router, and
  the coarse network needs more trunk than twigs.
- "A lake pooled behind a natural dam" is perched (see Look 2).

**Cost:** stream power at 64² is milliseconds in Rust. **Risk:** medium; the look depends on the
layer table.

### Look 5: a broken caldera with an island cone

`look5-caldera-s1-sheet.png` (24 / 25 / 15 / 9 %).

**Pipeline**

- A: a lobed elliptic ring whose peak heights vary along the arc, an off-centre island cone, and
  one breach azimuth.
- B: a steep inner wall with drifting terrarium terraces and a gentler outer flank. A gorge is cut
  through the rim at the breach.
- C: the table fills the bowl.
- D: undercuts and a waterline notch.

**What the camera sees:** a jagged necklace rim with terraced inner walls, a lake with a stepped
island cone, and a gorge breaking the wall with a fall.

**Hard parts**

- With one shared table, a lake inside the caldera can't sit higher than the ground outside. The
  fall has to run **into** the caldera from higher outer ground, or from a rim spring. Flux's
  outflow fall needs a perched caldera lake (the Look 2 hydrology).
- The world's repeat across the seams shows: every 64 m another caldera. That is fine at 512² with
  haze, and 1024² should hold one caldera among other features.
- The prototype's lake is smaller than Flux's (9 %). The inner-wall falloff is the knob.

**Risk:** low to medium.

### Look 6: fjords and headlands

`look6-fjords-s1-sheet.png` (25 / 61 / 23 / 27 %).

**Pipeline**

- A: two meandering trunk troughs that wrap the world, each with four tributaries.
- B: U-profile carve (flat floor, steep walls) into a terraced high plateau. Trunk floors sit 1.4 m
  below the table, so they become long inlets. Tributary floors **hang** 3–5.5 m above it, so their
  mouths are falls.
- C: plateau hollows deeper than 0.35 m fill to their own spill as tarns.

**What the camera sees:** long branching inlets between cliff walls, a high stepped plateau with
small tarns, and falls where side valleys meet the inlet.

**Hard parts**

- Tarns are perched (Look 2 hydrology). Without that package, either they drain or they go.
- The hanging falls need a supply: springs, or the upper catchments' rain.
- The walk graph runs along shores and the plateau, and the steep walls cut it.

**Risk:** medium.

### Build order

1 (stacked masses) → 3 (karst) → 5 (caldera) → 4 (mesas) → 6 (fjords) → 2 (valley lakes).

The first three run on today's single-table hydrology. Looks 4 and 6 need stream power or curve
networks and a few springs; their perched tarns and dammed lakes can come later. Look 2 *is* the
perched-lake package, so it waits for it.

---

## 5. Recommendation

**Build Look 1 first, as "the terrarium on a torus via slab stacks".** It is what Wrysk already
likes. It reuses the terrarium's parts (terrace law, halls, arches, spring and creek, tidy, soil)
and runs on today's water. It also proves all four stages, including the edit-loop split.

Build it as **a new compose/stack module beside `terrain_plan`, not an edit of the kernel sum**.
`terrain_plan`'s periodic fields, wrap helpers, basin audit and walk checks stay useful. Its Wendland
bumps become one element type among many.

**First buildable step.** A `stack` stage that:

- takes N masses (footprint SDF, storey heights, inset fields with negative-inset lips), one table
  lake basin and one spring;
- writes ground plus K≤3 slabs per column;
- sets the table by area share;
- hands spans to the existing finish.

Then render the stills harness's views for seeds 1–2 at 512².

**What would prove it**

- Wrysk, looking at the stills beside Flux `sheet-p1.png` and the terrarium-512 sheet, says it is
  in the right family. Nothing numerical approves a look.
- Descriptive readouts printed on every sheet (flat, >6 m, cliff, water, number of water bodies,
  storeys per mass), so map types can be compared across rounds.
- The walk gate passes, with the largest component and both windings reported.
- Geometry plus static checks take under 5 s at 512², measured.
- The hydrate settled-water check holds the table lake.

Two small follow-ons need nobody's taste:

- add the readouts to the existing stills harness, so the four current types are measured the same
  way;
- treat the "no planar shoulder" tests as specific to those smooth types. They can't apply to
  terraced types.

**In parallel, as its own package: multi-basin hydrology.** That means perched bowls with rock
shells, finite storage, and spill-to-spill routing: Minecraft's aquifer-cell-with-barrier idea,
adapted to a live sim. It unlocks Looks 2, 4's dammed lake, 5's outflow fall and 6's tarns.

**Later:** the GPU erosion preview (virtual pipes on wgpu compute), the Godot slider panel, and an
optional WFC composer for Look 1 (storey tiles with cliff and ramp edges, path-first seeding).

---

## 6. Concept-art prompts (references for Wrysk to judge, not decisions)

Use the style suffix from `flux3/prompts.md`, **plus this addition, because our world wraps:**

> the terrain continues past every edge of the frame as one seamless landscape, no floating island,
> no map border, no cut-away sides

1. **Stacked masses, close and walkable.** "Five chunky rock masses of three to five uneven storeys
   around a winding lake. Some faces are sheer from water to summit; others step back into broad
   grassy ledges. A thick natural arch with a curved underside joins two masses. Overhanging rock
   lips shade the ledges below. A narrow ramp of rubble climbs between two storeys. A waterfall
   leaves a high shelf and drops into the lake. Small ponds sit between the masses' feet."
2. **Karst towers with waterline notches.** "Thirty limestone towers of very different heights, some
   leaning, rising from a shallow turquoise marsh. Every tower is notched in at the waterline. A few
   bedding ledges carry hanging plants. Low rocky saddles join towers that stand close together.
   Sandbars and channels run between them."
3. **Two-tier mesas, alcoves and a slot canyon.** "High flat-topped mesas standing on a lower rock
   bench, both cut by winding canyons. The cliff bands are of uneven thickness, with talus slopes
   between. Dark alcoves sit under the hard caprock. One narrow slot canyon has a stream at the
   bottom. A canyon opens into a lake."
4. **Caldera with a perched lake spilling outward.** "An uneven jagged rim around a lake that sits
   higher than the land outside. The lake drains through a breach gorge in a tall waterfall onto the
   outer lowland. A small stepped island cone. Terraced inner walls with green ledges."
5. **Lakes on steps.** "A broad valley climbing in four low terraces, each tread holding its own lake
   at its own level. Short waterfalls link lake to lake down the steps. A long ridge with saddles
   runs along one side and drops as a cliff into the lowest and biggest lake."
6. **Organism-scale eye view.** "Ground-level view from 1 m height on a broad mid-level ledge of a
   stacked rock mass: dense alien plants on the ledge, the next storey's cliff rising 3 m behind with
   an overhanging lip, the lake far below through a gap, another mass across the water." This one is
   for judging scale and habitat, not the map.

---

## 7. Sources

1. Minecraft Wiki, *Noise router*. <https://minecraft.wiki/w/Noise_router>
2. Minecraft Wiki, *World generation* (continentalness, erosion, PV splines, 3D density, noise caves, carvers). <https://minecraft.wiki/w/World_generation>
3. Minecraft Wiki, *Aquifer* (16×12×16 cells, local fluid levels, barriers). <https://minecraft.wiki/w/Aquifer>
4. H. Kniberg, *Reinventing Minecraft world generation* (video). <https://www.youtube.com/watch?v=ob3VwY4JyzE>
5. Dwarf Fortress Wiki, *World* (40d). <https://dwarffortresswiki.org/index.php/40d:World>
6. Dwarf Fortress Wiki, *World tokens* (EROSION_CYCLE_COUNT, RIVER_MINS, OROGRAPHIC_PRECIPITATION). <https://dwarffortresswiki.org/index.php/40d:World_token>
7. Wikipedia, *Dwarf Fortress* (worldgen overview). <https://en.wikipedia.org/wiki/Dwarf_Fortress>
8. Veloren devblog, *This Week in Veloren 43* (Sharp's erosion postmortem). <https://veloren.net/devblog-43>
9. The Veloren Book, *Worldgen*. <https://book.veloren.net/internals/worldgen/worldgen.html>
10. Cordonnier et al., *Large Scale Terrain Generation from Tectonic Uplift and Fluvial Erosion*, CGF 2016 (cited by [9]).
11. Braun & Willett, *A very efficient O(n), implicit and parallel method to solve the stream power equation*, Geomorphology 180–181 (2013); see the Landlab FastscapeEroder docs. <https://landlab.readthedocs.io/en/latest/reference/components/stream_power.html>
12. M. Gumin, *WaveFunctionCollapse*. <https://github.com/mxgmn/WaveFunctionCollapse>
13. Game Developer, *How Townscaper works*. <https://www.gamedeveloper.com/game-platforms/how-townscaper-works-a-story-four-games-in-the-making>
14. O. Stålberg, WFC in Bad North, Everything Procedural Conference 2018 (talk; described in [13] and the 80.lv piece). <https://80.lv/articles/using-wave-function-collapse-algorithm-for-dioramas/>
15. Vintage Story Wiki, *WorldGen Configuration* (terrainYKeyPositions / Thresholds). <https://wiki.vintagestory.at/index.php/Modding:WorldGen_Configuration>
16. World Creator. <https://www.world-creator.com/en/index.phtml>
17. QuadSpinner Gaea docs, *Erosion* (512² preview parity with 4K/8K builds). <https://docs.quadspinner.com/Guide/Using-Gaea/Erosion.html>
18. Gaea 2.2 release (Erosion_2 fully on GPU, orographic controls). <https://blog.quadspinner.com/gaea-2-2-released/> and CG Channel coverage <https://www.cgchannel.com/2024/08/quadspinner-releases-gaea-2-0>
19. Mei, Decaudin & Hu, *Fast Hydraulic Erosion Simulation and Visualization on GPU*, Pacific Graphics 2007 (virtual pipes). <https://hgpu.org/?p=2256>
20. Jákó & Tóth, *Fast Hydraulic and Thermal Erosion on GPU*, Eurographics 2011 short. <https://diglib.eg.org/handle/10.2312/EG2011.short.057-060>
21. Št'ava et al., *Interactive Terrain Modeling Using Hydraulic Erosion*, SCA 2008. <https://dcgi.fel.cvut.cz/?p=60844>
22. Schott et al., *Large-scale Terrain Authoring Through Interactive Erosion Simulation*, ACM TOG 42 (2023). <https://history.siggraph.org/learning/large-scale-terrain-authoring-through-interactive-erosion-simulation-by-schott-paris-fournier-guerin-and-galin> and code <https://github.com/H-Schott/StreamPowerErosion>
23. Peytavie et al., *Arches: a Framework for Modeling Complex Terrains*, CGF 2009. <https://perso.liris.cnrs.fr/egalin/Articles/2009-arches.pdf>
24. Paris et al., *Terrain Amplification with Implicit 3D Features*, ACM TOG 38(5) 2019. <https://hal.archives-ouvertes.fr/hal-02273097>
25. Génevaux et al., *Terrain Generation Using Procedural Models Based on Hydrology*, ACM TOG 32(4) 2013. <https://hal.archives-ouvertes.fr/hal-01339224>
26. I. McKendrick, *Continuous World Generation in No Man's Sky*, GDC 2017. <https://gdcvault.com/play/1024265/Continuous-World-Generation-in-No>
27. S. Murray, *Building Worlds Using Math(s)*, GDC 2017. <https://gdcvault.com/play/1024514/Building-Worlds-Using>
28. izkeas, *Atlas-MapGenerator*. <https://github.com/izkeas/Atlas-MapGenerator>
29. Barnes, Lehman & Mulla, *Priority-Flood* (2014). <https://arxiv.org/abs/1511.04463>

Not verified: Valheim and Houdini specifics (no source read). Kniberg's video was not watched; the
spline description comes from [2].

## Appendix: prototype files

Folder: `/home/wrysk/wryskware/cubarium/art/gen/runs/terrain-creative-2026-10-23/opus/`.

- **Sheets:** `overview.png`, `c0-shipped-massif-approx-sheet.png`, `c1-lake-district-s1-sheet.png`,
  `look1-stacked-masses-s{1,2}-sheet.png`, `look2-valley-lakes-s1-sheet.png`,
  `look3-karst-s1-sheet.png`, `look4-mesa-canyon-s1-sheet.png`, `look5-caldera-s1-sheet.png`,
  `look6-fjords-s1-sheet.png`.
- **Scripts in `src/`:**
  - `tc.py`: periodic FFT noise, terrace/spline/hypsometric remaps, slab stacks, `sculpt3d`
    undercuts, fill-to-spill, an orthographic voxel ray-marcher;
  - `stream_power.py`;
  - `p1_stacked.py` … `p6_fjords.py`, `c1_router.py`, `baseline.py`.
- **Rerun:** `python3 src/<script>.py <seed>`, from `src/`. Each script runs in 8–18 s, almost all
  of it rendering, and is headless.
