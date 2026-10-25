---
design_status: exploration
last_reviewed: 2026-10-23
decision_refs: []
---

# Organic terrain generators for square torus worlds

Astra design review, requested by Wrysk, 2026-10-23. These are candidates for
implementation and visual selection, not accepted design decisions. Wrysk's
rejection of this scarp is specific: flat hill backs and the perpendicular,
linear lake. He still considers a scarp a possible map type and wants ridge,
massif, crater and more varied large worlds explored.

Recommendation: replace the strip profile as the square world's organizing
geometry with a small graph of landforms and catchments. Share periodic fields,
erosion, voxel finishing and validation; let each map type author a different
large shape. Make an organic scarp and ridge the first comparison. More noise
on today's profile would leave its most objectionable geometry intact.

## Evidence and scope

- Reviewed `runs/wrap-terrain-fix-2026-10-23/stills/{overview,scarp,seam-x}.png`
  and `runs/wrap-app-2026-10-23/e2e/01-opened.png`. Excluded `seam-z.png`, as
  instructed: its renderer lacked z laps. The repeated opening view makes the
  same long lake and wall arrangement particularly conspicuous.
- Reviewed SC2's available `terrain-quick/{plateau,massif,crater}/map-s1.png`
  under `art/gen/runs/sc2-study-2026-10-21/`. These are diagnostic top-down maps;
  rendered side-view stills were not present in that directory. They establish
  alternative layouts, not their success from every free-camera angle.
- Current code references below are from checkout `d87f0ac1`; the torus merge
  is `cfa81e2f`. SC2 references explicitly name historical commit `fb652cf0`;
  its map implementation is not assumed to be on main.
- Read the canon rules and ledger. No accepted entry selects these algorithms.
  The current square/free-camera instruction in
  `design/wrap-both-ways-plan-2026-10-23.md:21-45` governs this task; older fixed
  cutaway prescriptions do not govern these square maps. The art direction's
  continuous masses, ledges, banks, strata and cavities remain useful visual
  criteria (`design/art-direction/Cubarium_Art_Direction_v0.1.md:76-90`).
- The September [generation plan](../terrain-generation-plan-2026-09-21.md),
  [ecosystem proposal §3](../terrain-and-ecosystem-proposal-2026-09-16.md#3-generate-geography-before-vegetation)
  and [terrain foundations](terrain-ecology-foundations-2026-09-16.md) already
  propose feature-led drainage, physical units and preserving real depressions.
  They are exploratory history, not evidence that every proposed stage exists.
  Lore did not answer walkability; the code below supplies that evidence.

Working dimensions from the brief: 0.125 m voxels, 128 high (16 m), 512² columns
(64 m square), later 1024² (128 m square), both axes periodic. This is a small
habitat: “massif” means a conspicuous local rock mass, not a mountain range
compressed to organism scale. Reserve vertical space for soil, basins and life;
do not drive every summit into the height ceiling.

## 1. Why this scarp reads as inorganic

**The rear face is a boundary exposed, not a cliff shaped in plan.**
`Build::massif` rises with `((z-foot)/(depth-foot)).clamp(0,1)`, with crest,
terrace phase and storey varying along x (`crates/cubarium-voxel/src/terrarium.rs:1189-1215`).
There is no designed descending flank beyond the back. Domain warping changes
the sample positions, but the sampled profile still has that open end
(`terrarium.rs:1891-1929`). The last row meets the first; `scarp_row` and the
material roll move that join to mid-array without reshaping it
(`terrarium.rs:1297-1303,1327-1347`). Varying the crest makes a crenellated skyline
above a common, almost planar back face. In `scarp.png`, huge upright panels
read as slices through hills. A ragged upper edge cannot disguise the slice.

**The lake is a long cross-section swept through depth.** `lake_across` varies
the centre and width of one x cross-section with z; `lake_bed` repeats it from
row zero to `lake_back`, just short of the massif's foot
(`terrarium.rs:2078-2150`). Only its far end gets the explicit rounded closure.
The lowland can widen it into a bay, but its main direction remains perpendicular
to the x-aligned wall. `base_at` also slopes ground toward the same lake column
and rises with depth (`terrarium.rs:1218-1257`). This is coherent strip scenery,
but on a square it reads as a canal across a yard.

**Erosion cannot author the missing landform.** It already runs before the lake
grading (`terrarium.rs:1951-1955,2016-2074`), so that grading reinstates the lake's
prescribed shape and banks afterward. Hydraulic incision is capped, and thermal
relaxation moves only available loose sediment (`erosion.rs:108-129,294-334`).
Neither should be expected to turn the exposed back of a tall rock profile
into a richly articulated cliff. Raising the erosion budget is an expensive
way to attack the wrong stage.

**The old viewing direction survives in placement.** Halls find mouths by
searching forward through z; arches search a rear placement band
(`terrarium.rs:2236-2269,2332-2369`). The current main river search also excludes
steps past the profile's z ends even on a torus (`terrarium.rs:2472-2486`).
Rolling that frame makes the array seam ordinary, but retains a privileged
geological line. A new pipeline must remove this frame dependence, not merely
wrap its noise. The existing floor, shelf and arch construction remains useful
once placed in each feature's local frame.

## 2. Shared pipeline

### A. Author a small periodic landform graph

Use nodes for peaks, shoulders, saddles, basin bottoms and spill saddles; use
curves for ridge crests, valley axes and proposed drainage connections. Store
positions, widths and heights in metres. Separate stable random streams for
layout, detail, geology and cavities. Adding a cave must not move the lake.

Each recipe returns a `MacroPlan`, not a finished voxel world. Fit broad relief
around these features using smooth finite-support kernels and swept profiles.
Choose high ground and receiving depressions together; give proposed river
connections a descending grade, then check the actual field after fitting.
Avoid a global iterative optimizer for the first version. A handful of curves
can give one large coherent landform with subordinate shoulders and gullies.

Periodicity is a contract of every operation. Reuse `cubarium_rules::wrap::Wrap`
and `WrapM`; evaluate feature images across both boundaries. Curves crossing a
seam retain an unwrapped local coordinate and explicit winding. Do not rotate
an already tiled raster through an arbitrary angle: that generally breaks its
period. Place and orient features in the periodic domain instead.

For radial features, fade their influence smoothly to the shared lowland before
minimum-image distance reaches an antipodal ambiguity; alternatively sum smooth
compact image contributions. A radius clamp can leave a derivative crease even
when edge heights agree. Do not create a seam-centred smoothing moat.

### B. Add periodic warped relief and geology

Use a periodic two-component warp followed by periodic broad and ridged noise.
Both the warp and sampled field repeat in x and z, including all octaves.
Use integer lattice periods at each octave; resolve wavelengths in metres.
Keep the warp modest relative to the narrowest valley so it does not fold
tributaries across divides. Broad relief organizes the map; mid-scale spurs
break symmetry; fine detail is restrained near channels and walking surfaces.

Make hardness a separate periodic, height-dependent field. Layers can tilt and
wander locally without becoming global horizontal stairs. Correlate erodibility
with geology; derive sediment from transport rather than painting fertility
with the elevation noise. Increasing from 64 to 128 m should add features at
similar physical sizes, not double one hill and its shelf widths.

### C. Erode a heightfield, retain a basin hierarchy

Reuse the existing stream-power erosion and sediment repose mechanisms first:
`erosion.rs:50-177` already routes discharge, entrains, transports and deposits;
`erosion.rs:189-197` wraps both axes. Droplets are an alternative experiment,
not an additional mandatory solver. Their travel length and count would need
explicit bounds, especially on a closed torus.

Keep **physical terrain**, **derived routing surface** and **live water** distinct.
Today's priority flood starts at the global minimum (`erosion.rs:255-292`);
it is useful for spill routing but is not a complete multi-lake storage model.
Build basin labels, volume-to-level curves and a spill/merge hierarchy. Preserve
selected terminal bowls; transfer runoff beyond a basin only after its model
storage reaches the spill. Do not seed every basin as an unlimited drain, and
do not physically fill all depressions to the analysis surface.

Priority-Flood's published construction starts at domain edges; our closed
domain needs interior terminal handling. That adaptation and finite basin
storage are Cubarium work, not guarantees supplied by the paper.
([Barnes, Lehman and Mulla](https://arxiv.org/abs/1511.04463))

Start geological work on a 0.25 m grid: 256² / 512² samples for these two sizes.
Use a fixed iteration budget, with no convergence loop of unbounded duration.
Conservatively remap sediment volumes using cell area when refining to 0.125 m;
interpolated depth alone is not an accounting policy. Recompute drainage on the
final grid, preserve sill ordering and cut only the necessary channel reaches.
Do a small bounded full-resolution cleanup, not another full erosion history.
Report geological material removed/deposited separately from deliberate layout
sculpting. Model rain never becomes free water in the live inventory.

### D. Voxelize, then add local three-dimensional habitat

Allocate the dense volume once. Reuse the staged generator's layered material
and hollow mechanisms (`generate.rs:623-655,1506-1544`) and the terrarium's halls,
arches, unsupported-solid removal and surface soil pass
(`terrarium.rs:2236-2380,3430-3519`). These are two existing paths to reconcile;
today's terrarium `lay_ground` itself is mainly rock with a soil mantle and
protected basin rock (`terrarium.rs:2153-2177`), not the full staged strata path.

Place openings in local cliff/stratum frames, with real roofs, abutments and
floors. Orient mouths toward adjacent open space; use sky connectivity rather
than one camera's visibility. Keep broad continuous masses, with occasional
stacked shelves and chambers, not a cavity quota per hill. Preserve a protected
basin shell, its spill lip and channel clearance through every carve and tidy.
Recheck the resulting 3D void connectivity: a heightfield cannot see a cave leak.
Final soil finishing must respect depositional and exposed-rock distinctions
instead of restoring the same mantle everywhere.

### E. Found water, then check the actual habitat

The basin plan predicts capacity; the existing closed-cycle water solver decides
what remains wet after founding showers and rest. Keep its water ledger. A high
spring is an internal transfer from the existing reservoir mechanism, not a
new infinite source. Route it on the finished field and validate its outlet.

Today's installation records one `spring_cell`, one lake datum and a lake-floor
drain mask (`terrarium.rs:1317-1359`). Multiple geometric basins are possible;
independently sustained water levels are not obtained by duplicating that datum.
First keep one principal aquifer-connected basin and one spring; secondary
bowls hold finite rain/runoff behind real rock and spill lips. Audit `hydrate`
and founding before offering perched lakes: no blanket fill to one global head,
and no secondary floor accidentally included in the principal lake's drain.
Multiple springs or separate reservoirs are a later explicit hydrology package.

Run lake and walk checks after voxel finishing and water settling. Current
`walk::around_the_torus` requires **some component** with `round_x`, `seam_x` and
`seam_z`; it neither requires every support face to join nor requires `round_z`
(`walk.rs:179-208`). Keep that minimum for this work, report largest-component
coverage and both windings, and inspect routes to usable food and shores.
An optional isolated cliff ledge is not automatically a failed world.
`found.rs:290-305` has a structural walk refusal, while `generate_with_a_lake`
reports walking descriptively and preserves explicitly requested seeds
(`crates/cubarium-voxel-sim/src/found.rs:455-487`). Do not mistake that diagnostic
path for proof that a candidate passed the intended founding gate.

### Cost envelope: proposed allocations, not benchmark results

The brief reports ~32 s generation / ~4.6 min founding at 512² and ~4 min
generation at 1024². No timing was run for this review. The following are
engineering targets on the same host, release settings and one-L3 worker pool;
they must be calibrated in the first shared package.

| Stage | Work bound | 512² allocation | 1024² allocation |
| --- | --- | ---: | ---: |
| Macro graph and coarse raster | Bounded feature count per area; local spatial bins | 1 s | 4 s |
| Periodic noise/geology | Fixed octave count, linear in columns | 2 s | 8 s |
| Erosion and initial basin analysis | Fixed coarse sweeps; heap/sort passes roughly O(N log N) | 8 s | 32 s |
| Voxelization, cavities and finish | One volume; bounded local carves and whole-volume passes | 20 s | 80 s |
| Final drainage, quantized basin audit, walk graph | Bounded floods/routes; no per-source whole-map search | 12 s | 48 s |
| **Total allocation / provisional ceiling** | Geometry and static checks, excluding water rest | **43 / 45 s** | **172 / 180 s** |

These allocations include channel corrections; they do not multiply by a retry
count. Cache layout/erosion if channel width needs correction: today's `terrain`
can replay its entire pass up to four further times (`terrarium.rs:1263-1294`).
Time each stage and count those replays before optimizing. Avoid silently solving
a slow seed by repeatedly drawing another. Cap expensive repairs and report failure.

Full-resolution columns grow fourfold; at height 128 the dense volume grows
from 33,554,432 to 134,217,728 cells. Twelve f64 column arrays alone would occupy
24 / 96 MiB, before heaps, masks or dense materials. Reuse scratch arrays and
drop coarse workspaces before voxel finishing; no copied world per basin.
Water rest remains separately timed under its existing bounded founding budget;
this plan does not claim to remove the other ~4 minutes at 512².

## 3. Candidate map cards

All parameter ranges below remain visual tuning choices. Geometry and ecology
share the same ground; no painted biome promises success independently of water,
light, soil and reachable resources. Shape the situation rather than reward an
animal for travelling. If a stock accumulates later, ask which ecological role
should consume it before changing rates; terrain variety alone does not balance it.

**Organic scarp — a retreating cliff with shoulders.** From the free camera:
an irregular escarpment, projecting buttresses, re-entrant gullies, talus fans,
and a broad upland falling away behind it. Use finite fault-like segments or an
asymmetric periodic ridge with a broad return slope; a single noncontractible
curve cannot simply divide a torus into a global high side and low side. Offset
segments, vary retreat and height, and let some gullies cut through shoulders.
Parameters: cliff height, segment length/curvature, retreat amplitude, resistant
cap depth, back-slope run, saddle spacing. Water gathers in lobed foot basins
and crosses the cliff at a few low points; sunny uplands, shaded foot recesses
and depositional fans give different habitats. No universal cliff-to-lake right angle.

**Ridge — an uneven spine with two distinct flanks.** From above, one winding
crest and subordinate spurs; from low views, overlapping shoulders and readable
saddles. Fit unequal flanks around a curved spine rather than reflecting today's
profile. Let tributaries indent both sides without becoming a repeated comb.
Parameters: crest length, unequal flank widths, saddle depth, spur spacing,
relief and basin offset. Separate catchments can feed two low hollows; saddles
connect forage patches while exposed shoulders stay relatively dry.

**Central massif with a high spring — one landmark, several routes around it.**
A dominant mass visible from all sides, with unequal lobes and a sheltered
spring shelf below the summit, draining to an off-centre foot lake. A compact
uplift cluster plus branching valleys avoids both a perfect cone and SC2's
pinwheel tendency. Parameters: footprint, summit cluster separation, shoulder
width, incision depth, spring height and lake volume. Keep the local footprint
clear of its antipodal distance ambiguity; translate the whole recipe to test
seam crossings. The descending wet corridor connects high shade, dry shoulders
and a receiving flat without making every slope equally fertile.

**Crater lake — an uneven enclosing rim.** The camera finds a sheltered water
body, an irregular necklace of peaks, one low overflow saddle and a gently
descending exterior. A displaced, lobed bowl and variable rim heights keep it
from reading as a washer. Parameters: bowl aspect ratio/depth, rim width and
continuity, peak spacing, low saddle and marsh-shelf breadth. Tributaries descend
the inner slopes; overflow begins only at the true sill. Rock containment must
survive caves. Inner wet benches and exterior dry terrain provide contrast;
give ground-dwelling founders an actual route through the rim's lower terrain.

**Several valleys and lakes — a 1024² landscape of connected neighbourhoods.**
Two or three broad valleys and differently sized basins are an initial candidate,
with intervening ridges and one quieter plain. The camera should discover new
places while moving, rather than see the same hill made twice as wide. Parameters:
catchment count/area, divide height, basin storage, spill connections, valley
spacing and subordinate relief. Build an acyclic descending drainage graph up
to explicit basin storage; no continuously downhill river can loop forever on
a periodic heightfield. Distinct lake levels need protected perched bowls and
the shared multi-basin audit. Moist corridors and dry crossings give dispersal
choices, without forcing every basin to become a perennial lake.

**Exotic A: breached caldera with an inner rock island.** An offset inner mound,
crescent water and one broad breach create nested views and a memorable silhouette.
Parameters: island offset/height, breach width, outer rim fragmentation and
water depth. A shallow saddle can connect the island at low water; a deeper
version genuinely isolates it and must be founded accordingly. Use the crater
pipeline plus a second uplift, not a special water renderer. Wrysk chooses
whether the result is delightfully strange or too emblematic.

**Exotic B: eroded fins and hanging gardens.** A few oblique resistant rock ribs,
soft intervening gullies and occasional natural bridges make strong parallax.
Parameters: rib spacing/curvature, layer dip, undercut reach, bridge frequency
and shared lowland width. Sheltered pockets retain sediment; lower channels
connect to a containing basin. Leave substantial continuous ground around the
fins so this is habitat rather than a shelf display. No floating masses and no
need for live groundwater karst simulation; this is a stylized geological recipe.

### Where WFC fits

Try a toroidal 16² / 32² coarse grammar later, at roughly 4 m per macro cell:
ridge continuation, saddle, valley confluence, basin and open lowland. Tiles
carry boundary heights/slopes and channel ports, not finished rock blocks.
Solve periodic adjacency from the outset, then fit continuous fields and erode.
WFC supplies local compatibility and can encounter contradictions; it does not
by itself prove descending drainage or global routes.
([Author's implementation and explanation](https://github.com/mxgmn/WaveFunctionCollapse))
Our proposed global graph checks and bounded-restart fallback are additional
work. Keep the direct feature graph as the first implementation and fallback.
Compare a pure periodic fractal baseline through the same downstream stages;
Wrysk can prefer its less composed look. Neither WFC nor fractals should block
delivery of the four requested map families.

## 4. Sol implementation packages and acceptance

Proposed filenames below are new interfaces, not claims that these modules
exist. One shared owner integrates changes to `terrarium.rs`, config/registry
and report plumbing. Map workers own separate files after that interface lands;
they should not independently fork the generation pipeline. Before edits,
trace callers of the affected symbols. Follow WORKING_POLICY.md: safe Rust,
named tunable fields with units, focused mechanism checks, no pinned world hashes.

| Order/package | Files and interface | Reviewable result / specific acceptance |
| --- | --- | --- |
| P0 shared layout and periodic fields | New `cubarium-voxel/src/terrain_plan/{mod,fields}.rs`; integrate `terrarium.rs`, `generate.rs`, `noise.rs`, recipe/config registry | `MacroPlan` → metre-valued bedrock/sediment/hardness fields; bounded curves, basin intents and feature frames. Tiny translated fixtures retain height/slope/material continuity across x, z and corner; baseline timing by stage. |
| P1 shared erosion, basins and finalization | New `terrain_plan/{basins,finish}.rs`; adapt `erosion.rs`, `hollows.rs`, terrarium finishing; audit `hydrate.rs` and `cubarium-voxel-sim/src/found.rs` | `PreparedTerrain` carries voxel material, principal spring/drain, basin labels/spills/capacity and reports. Erosion conservation, two communicating basins, a perched bowl and a cave-leak fixture; late cuts cannot silently break sills. First make a simple graph-generated map end to end. |
| P2 scarp | New `terrain_plan/scarp.rs`, one study config | `ScarpRecipe::layout` returns `MacroPlan`. Show curved, retreated cliff fronts and a separately shaped lake from front and back; no exposed array-cut back. |
| P3 ridge | New `terrain_plan/ridge.rs`, one study config | Same interface. Unequal flanks, actual saddles, tributaries on both sides; compare directly with P2 at the same physical scale. |
| P4 massif | New `terrain_plan/massif.rs`, one study config | Same interface. High spring reaches the foot basin on final voxels; no polar pinch or repeated radial wedges. |
| P5 crater | New `terrain_plan/crater.rs`, one study config | Same interface. Closed bowl with an explicit spill lip, variable rim and usable outer ground; water holds after final carve. |
| P6 several catchments | New `terrain_plan/valleys.rs`, 1024² study config | Same interface plus multiple basin intents. Distinct storage/spill records, finite filling and fourfold-area timing; no per-basin world clones or unlimited water. |
| P7 exotic variants / optional WFC | New `terrain_plan/{caldera,fins}.rs`; `grammar.rs` only for the WFC comparison | Caldera reuses crater; fins reuse layer/cavity operations. Each exports the same plan and passes the shared checks. WFC has a work cap, reports fallback and passes graph validation. |

P0–P1 come first; P2–P5 can then be independently implemented against the stable
contract, with scarp/ridge stills reviewed first. P6 depends on the multi-basin
part of P1, not on completing all four map types. P7 is optional exploration.
Expose each working type through ordinary map selection; ecology balance is
not an invented release gate. Report visual and mechanical failures honestly.

Reuse SC2's map names, parameter intent and camera harness, not a wholesale
polar remap of its voxel volume. At `fb652cf0`, `terrarium.rs:1432-1461` copies
completed ring columns into the square, and `:1542-1551` maps angle/radius to
integer source columns. That can pinch features toward the centre and distort
channel widths. Direct Cartesian periodic fields avoid needing to repair those
distortions afterward. SC2's `crates/cubarium/examples/sc2_stills.rs` supplies
four 35° obliques, a 12° low view and a top view; adapt its fixed cameras to the
current torus renderer rather than retaining its older backend assumptions.

Every package inherits these acceptance conditions:

- **Look:** headless stills, seeds 1 and 2 initially, fixed camera poses/light/
  water stage across alternatives: four sides, low cliff view, top view, plus
  x/z seam and corner views. Include bare geometry and the ordinary populated
  look. Wrysk judges silhouette, basin shape and habitat; numerical passes
  cannot approve the look. A translation comparison moves the landscape across
  seams without giving it a new layout seed. No captures are generated by this review.
- **Seams:** periodic values at equivalent coordinates and consistent derivatives,
  materials, fluxes, cavities and routes. First/last stored samples are neighbours,
  not duplicate values. Tiny seam-straddling basin/ridge fixtures plus translated
  variants catch mistakes; a percentile seam score alone can hide a long wall.
- **Lakes:** audit actual voxel containment, spill elevation and accessible water;
  run the existing short settled-water gate. Inspect each intended lake, not just
  total area. A small rain/rest check exercises the closed ledger; long ecological
  runs are unnecessary. Preserve explicitly requested failed seeds for inspection.
- **Walk:** pass today's gate at the founding climb setting; report disconnected
  habitat, `round_z` and food/shore access separately. Do not flatten all cliffs
  or require universal accessibility to satisfy an unstated stronger rule.
- **Cost:** provisional 45 / 180 s geometry ceilings, timed separately from
  founding/rest; first package revises allocations if measurements contradict
  them. Bound candidate retries and report total user wait as well as per-seed
  time. Checks use tiny fixtures; full-size timing/captures are explicit lab jobs,
  with each simulation's worker pool within one shared L3 and headless output.

## 5. Choices for Wrysk, made by looking

1. **Scarp character:** a long winding escarpment with a broad back slope, or
   several separated cliff masses with valleys between? Show equal-height views.
2. **Mass and water:** one dominant massif/crater and one substantial lake, or
   several quieter hills and smaller waters? Compare at equal extent and water budget.
3. **Strangeness:** mostly eroded grounded shapes with occasional arches, or
   conspicuous caldera islands / fins and hanging shelves? Show the same low
   camera scale so organism-sized habitat remains legible.

These choices select visual directions. Basin accounting, seam correctness and
bounded work are implementation responsibilities; they do not need a taste vote.
