---
design_status: exploration
last_reviewed: 2026-10-31
---

The main failure is the CPU path that prepares the picture, and its ownership model. Separate threads exist, but packing can exclude drawing. The GPU renderer already has useful machinery. Replacing Godot, wgpu, or the terrain rasterizer is not the first remedy.

This is a source review of `1747f43eefe0`, informed by the supplied live profile. No build, test, game, or capture was run. Proposed timings below are engineering budgets, not measured results or promises. This note accepts no new design decision.

For citations, `H/` means `crates/cubarium/src/sink/gpu/`; `G/` means `crates/cubarium-gpu/src/wgpu_backend/`; `S/` means `crates/cubarium-session/src/`. All line numbers refer to this checkout.

D-0005 keeps Godot as the app and Rust as the world renderer. It also requires interpolated motion and moving packing off the simulation's critical path (`design/0_Canon/DECISIONS.md:65–75`). The later direction calls for the render core, smooth edges, and at least 60 fps at 4K (`design/renderer-look.md`, "The renderer's architecture", "The camera's look and render scale", "Frame rate and target cards"). These recommendations preserve that split and the existing art; occupancy and appearance need not share a representation (`design/art-direction/Cubarium_Art_Direction_v0.1.md:154–158`).

The profile is strong evidence of CPU preparation pressure. It does not measure camera latency or prove a two-second pack. Its `flat-by-thread.txt` has `Tracker::update` at 7.00% of the sampled total, `PlantTracker::detect` at 2.97%, and `fill_with` at 1.90%. The brief gives approximately 33%, 11%, and 8% within their thread groups. These denominators differ. Linux's truncated `cubarium-hosted` name also cannot distinguish the packer, presenter, and similarly named workers. CPU self samples omit blocked time. The reported 13–21% GPU utilization suggests starvation, but does not establish the GPU frame cost once fed continuously.

Profile source: `/tmp/claude-1000/-home-wrysk-wryskware-cubarium/56f0ddde-1404-4e20-9b6c-1aba0e4e77ad/scratchpad/render-profile-1031/flat-by-thread.txt:1–31`. Wrysk's approximately 0.5 pictures/s is a user observation, distinct from the shell's reported 120 fps.

The current path has two publication paths from the same simulation. Feed construction precedes the render hook on the simulation thread:

```text
20 Hz session loop, authoritative CPU world
  ├─ feed Tracker → chunks + Frame → session ingest → query/legacy view cache
  └─ LiveHook → SnapshotCopier → PackLane → pack worker
                                           ↓ same SinkState mutex
Godot camera controls → presenter → GPU upload / mesh sync → GPU passes
                                           ↓
                            frame mailbox → WorldView texture
```

| Owner | Driver and work | Evidence |
| --- | --- | --- |
| Session loop | Commands and a tick deadline. Runs simulation ticks, observer work, feed, render hook, then publication. The nominal period is 50 ms; expensive work stretches it. | `S/session.rs:1559`, `1687–1716`, `1754–1848`; `crates/cubarium-voxel/src/lib.rs:148` |
| Simulation workers | Water and task-pool workers perform simulation work beneath that loop. The supplied profile reports 12 of each. Their concurrency does not remove serial feed/hook work. | Brief's per-thread evidence; tick call at `S/session.rs:1788–1815` |
| Ingest worker | Receives session messages and maintains the view/query hub. This is not the GPU world snapshot consumer. | `S/session.rs:569–578`, `2255–2308` |
| Render hook | Copies at most an available snapshot slot after the loop's ticks. If the pack lane is occupied, remembers that another snapshot is owed. | `H/hosted.rs:2753–2767`, `2807–2811` |
| Pack worker | Applies the CPU mirror, rebuilds presentation data, and stages uploads. Can retry while lighting arrives. | `H/hosted.rs:1194–1238`, `1972–1987`; `H/voxel.rs:1710–1719`, `1760–1874` |
| Presenter | Attempts frames at configured fps, polls completion, reads camera controls, advances the camera and submits the render core. Separate warming/lighting workers provide derived data. | `H/hosted.rs:1647–1753`, `1937–1966`, `2074–2094`; `H/voxel.rs:2705–2721` |
| Godot WorldView | Services the GPU handoff and takes a completed frame each Godot process callback. If none exists, the previous texture remains. CPU image upload is a fallback. | `game/world/world_view.gd:924–940`, `1086–1123`; `crates/cubarium-godot/src/renderer.rs:215–263` |

The snapshot is already partly incremental. Terrain is shared and versioned; free water copies the wet set; pore water uses sweep windows. Flora, ground, cover, and fauna are still copied broadly (`H/snapshot.rs:321–483`). The packer reconstructs stands, plant changes, canopy, styles and composed voxel texels. It records changed bricks and uploads them (`H/voxel.rs:2615–2755`, `3364–3422`, `3716–3947`).

The app normally draws a 4× MSAA mesh primary, with hardware sun where available. The render core also retains a ray primary. Life passes follow terrain; water follows life; atmosphere, particles, bloom and resolve finish the image (`G/render_core.rs:236–242`, `2403–2508`, `2514–2572`, `2596–2646`). Water already builds surface geometry in GPU compute, by dirty chunks (`G/mesh_core/water.rs:1198–1239`). This is not a wholly CPU renderer, nor a fresh proposal to implement GPU water meshing.

**A moved camera does wait on packing today.** `pack_snapshot` takes `self.sink.lock()` at `H/hosted.rs:1195`, holds it across `stage_snapshot`, and releases it at 1221. `present` takes the same mutex at 1269. Camera changes can redraw without a new content version (`H/hosted.rs:1722–1753`), but cannot get through that lock. Upload-triggered CPU mesh classification also runs inside presentation (`H/free_cam.rs:1105–1112`).

The flaws, ranked by impact:

1. **Packing and drawing share exclusive ownership of the renderer. Very high confidence.** A slow pack blocks camera advancement, submission, and completion delivery despite the separate presenter thread. That directly violates a smooth-camera design. A faster shader cannot repair it. Existing bounded mailboxes and asynchronous GPU handoff solve different waits. The current clock also anchors motion to completed packs (`H/hosted.rs:1222–1231`, `792–797`); interpolation cannot reconstruct missing state indefinitely.

2. **The live app pays for a second, eagerly constructed world view on the simulation thread. Very high confidence.** The Godot session inherits `feed: true` (`crates/cubarium-godot/src/lib.rs:117–121`; `S/session.rs:87–94`). Before the render hook, `feed()` compares water, rebuilds surface/vine records, serializes dirty chunks, and constructs all plant/animal frame arrays (`S/session.rs:1833–1840`, `1874–1895`). Current WorldView consumes renderer frames instead. `take_view` remains used by legacy views, tools and tests, so make this an explicit subscription rather than deleting the API. The ingest worker receives already-computed results; it does not move this cost off the simulation loop.

3. **Changes are repeatedly rediscovered, and some local plant changes trigger global reconstruction. High confidence.** Feed compares both current and previous wet sets, then sweeps pore values (`S/feed.rs:594–637`). The packer repeats wet-set comparison and pore evaluation (`H/voxel.rs:3736–3802`), then composes dirty cells and compares the result again (3868–3899). Surface/vine feeds construct new collections before comparing them (`S/feed.rs:445–523`). One qualifying plant-cell change can make `PlantTracker` gather the entire stamped plant set, sort it, rebuild ownership, and recompute sway weights (`H/plants.rs:312–335`, `462–548`). There are useful no-change fast paths; it would be inaccurate to say every pack rebuilds everything.

4. **The shared composed-voxel stream erases the reason for a change. High confidence in the mechanism; medium confidence in its share of this incident.** Any carried tile can invalidate mesh classification, even when terrain change is explicitly `None` (`H/free_cam.rs:1084–1109`; `G/render_core.rs:2823–2838`). Mesh sync then reloads classes from those cells (`G/render_core.rs:1589–1614`; `G/mesh_core.rs:1858–1865`). `Solid::reload` avoids remeshing when classes are unchanged, but still scans the supplied region; a whole reload creates up to 16 scoped threads (`G/mesh_core/mesher.rs:140–216`). Water or appearance changes should not require proving again that terrain topology stayed the same. This is not evidence that every rainy tick remeshes the entire terrain.

Incremental fixes have helped particular cases. Terrain changes already carry a journal and dirty bricks (`S/feed.rs:558–592`; `H/snapshot.rs:329–375`). The old synchronous mesh-upload wait has also been removed from ordinary frame updates (`G/render_core.rs:1581–1586`). Keep those gains. The architectural problem survives because discovery, composition, and invalidation still repeat across representations, and all remaining pack work still excludes drawing. A mostly dry world benefits from sparse shortcuts; rain broadens the changed set. At roughly 200,000 stands, even a cheap whole-list pass matters.

The local hot spots are `pow`/`exp`/`round`, allocation and sorting, pore lookups, and particular mesh/light kernels. Cache weights, quantize appearance once, reuse allocations and improve locality after correcting ownership and update scope. None alone provides a frame-time bound. The profile does not justify replacing the entire simulation with a GPU solver or changing engines.

The proposed design has five parts:

1. **Keep authoritative ecology on the CPU and a compact, persistent visual world on the GPU.** CPU state retains exact water, soil, plant and animal values for simulation, saves and queries. GPU state contains terrain/materials, water fill, visible wetness, lighting inputs and instance records. These are derived copies with explicit versions, not a second simulation. Camera movement reads the existing GPU world and changes uniforms. It never requests a new world pack.

2. **Record changes where simulation writes occur.** Use separate journals for terrain topology, free water, soil runs/columns, plant appearance/shape, ground/vines, and animal poses/events. A tile bit is a cheap candidate mark; a journal supplies IDs, versions and removals. A dirty bit alone supplies neither a stable value nor a safe cross-thread lifetime. The existing terrain journal is the pattern to extend, not evidence that no dirty tracking exists.

   Mark both source and destination of moves and both sides of exposed boundaries, including torus seams. Soil bucket changes mark their represented runs/columns; do not expand them into millions of CPU pore lookups. Plants publish a compact visual state after their tick work, including lifecycle removals. Distinguish a colour/wetness change from a shape change. Evaluate quantized visual equality once at publication if useful; avoid reconstructing full geometry to discover equality.

   Water workers accumulate local tile bits or exclusive tile journals, then merge at the tick barrier. Avoid a global mutex or contended atomic operation per water transfer. For 16³ tiles there are 8,192 tiles: a candidate bitset is only 1 KiB per channel. Marking all of them during rain is legitimate. Once updates are dense, send contiguous tiles or a complete field instead of millions of keyed records. Dirty tracking removes discovery work; it cannot make actual widespread changes sparse.

3. **Publish immutable snapshots and render independently.** The simulation owns writes. A preparation worker owns conversion and optional CPU remeshing. The presenter alone owns mutable GPU/render state. Two or three reusable publication slots carry compact changed pages and instance arrays. Never clone the full ecological world each frame. Never read a live mutable vector from the preparation worker.

   Each packet names world generation, simulation time, channel versions and its base version. Consumers have independent cursors. Dropping an intermediate packet must union its dirty regions, include deletions, and replace them with the newest values. Alternatively publish a cumulative delta from the acknowledged base. Journal overflow produces a bounded resnapshot. Never apply a delta to the wrong base or clear shared marks when only one consumer has read them.

   The renderer keeps drawing a complete front version while a back version is uploaded or built. Publish resource handles only at a safe boundary; retain old GPU resources until their submissions retire. Recycled back buffers must catch up from their own versions. Double buffering does not by itself solve stale bases or in-flight reuse. Use changed pages rather than duplicating every mesh and texture.

   New camera input always takes priority over optional world preparation. Cap admitted upload/build work per frame and batch contiguous copies. Keep at most a small number of GPU frames in flight. A separate CPU worker cannot protect frames from a giant compute dispatch submitted ahead of them on the same GPU queue; split such work too. Keep the existing GPU-to-Godot handoff.

4. **Render each kind of content in its natural form.** Retain chunk terrain meshes and their current shading. Remesh topology changes and affected neighbours only. Update material/wetness data independently. Keep the voxel hierarchy where ray queries and custom lighting use it. There is no evidence here that switching primary visibility to ray marching would cure this incident.

   Plants become stable instances of shared species/growth geometry, keyed by ID. Shape changes replace only that plant's geometry or instance choice. Foliage fullness, colour, emission, sway and transitions are shader parameters. Share authored geometry and precomputed sway weights; retain the existing silhouettes and growth behaviour. At distance use screen-size LOD and clustered draws. A 200,000-instance table is manageable; 200,000 independent draws or rebuilding every occupied plant voxel is not the intended design. Keep a separate coarse occupancy/attenuation representation for shadows and simulation needs.

   Animals use shared rigged meshes and per-instance transforms/animation state. Publish all ~1,000 poses cheaply, independently of slow vegetation/water work. Interpolate two timestamped states on the render clock, normally about one 50 ms tick behind; allow bounded extra buffering for jitter. Handle wraps, births, deaths, pauses and speed changes explicitly. Skin and animate on the GPU. Existing figure tracking is a starting point (`H/voxel.rs:1805–1815`), not missing functionality to reinvent. If the simulation falls behind, hold the last valid pose after a bounded horizon; the camera still moves.

5. **Use GPU compute for bulk visual derivation.** Extend the existing water builder with typed water updates and bounded dispatches. Generate exposed water faces/normals, visual wetness, occupancy reductions, plant culling and indirect draw lists on the GPU. Expand compact soil descriptions there when the image needs them. Update canopy/appearance lighting from compact inputs without round-tripping through a composed CPU texel atlas. Preserve separately the CPU light/water quantities that ecology actually reads.

   Rain streaks, ripples and swaying leaves run on presentation time with weather parameters; their decorative detail need not be simulated voxels. Rain's accumulated water remains authoritative simulation state. Keep full 3D water for caves, stacked pools, waterfalls and slices; a single heightfield is insufficient. GPU simulation is a later, separate option if actual simulation ticks remain over 50 ms. It needs a plan for CPU queries, conservation, saves and synchronization; it is not required to stop camera stalls.

The size arithmetic supports this direction, subject to measuring the kernels. A 512×512×128 world has 33,554,432 cells. Below, MiB means 2²⁰ bytes. R16 water is a proposed display encoding, not a change to simulation precision; validate thin films and transitions. R32 doubles its transfer/storage numbers if needed.

| Payload | Bytes per publication | At 20 publications/s |
| --- | ---: | ---: |
| Terrain IDs, R8 | 32 MiB once; then edited tiles | Normally negligible relative to water |
| One changed 16³ material tile | 4 KiB, plus boundary work | Edit-dependent |
| Water covering 1–4 full horizontal layers, dense within those layers | 0.5–2 MiB at R16, before tile padding | 10–40 MiB/s |
| One million arbitrary changed water cells | About 8 MiB at 8 bytes/indexed record | About 160 MiB/s |
| Entire 3D water field changes | 64 MiB contiguous | 1.25 GiB/s |
| Entire visible-wetness R8 volume changes | 32 MiB; usually send soil runs instead | 0.625 GiB/s if sent at 20 Hz |
| 200,000 plant records, 64 bytes each | 12.2 MiB for all; 0.12 MiB at 1% changed | 244 MiB/s even if every record changes |
| 1,000 animal records, 64 bytes each | 62.5 KiB | 1.22 MiB/s |

The first water row is an illustrative surface case, not a bound on rain. Many thin wet cells spread vertically can touch every tile. The dense fallback bounds transfer volume and avoids pathological sparse bookkeeping. Half the voxels changing does not imply half the screen must be shaded twice.

Assume, for planning only, 8–16 GiB/s of effective host-to-device transfer bandwidth after overhead. A full R16 water field takes about 4–8 ms of transfer per 50 ms tick. Sending water, full R8 wetness and every plant record is about 108 MiB/tick, or 2.1 GiB/s: roughly 7–14 ms of transfers per tick. Spread this across three camera frames rather than blocking one frame. Batch many tiny updates before issuing GPU copies. Actual link speed and queue contention must be measured.

CPU publication has a separate cost. Converting a complete f64 water array reads 256 MiB and writes 64 MiB; at an assumed effective 25–60 GiB/s memory throughput that alone is roughly 5–13 ms. Do not hide that inside a claimed sub-millisecond snapshot. Reuse compact values produced in the water write/merge pass, or budget this conversion on the preparation worker. Dense soil expansion and rebuilding all plant geometry would invalidate the budget.

| Stage | Proposed steady-state allowance | Overload behaviour |
| --- | --- | --- |
| CPU simulation | ≤40 ms of each 50 ms tick | If exceeded after feed removal, profile simulation separately; rendering cannot create 20 real ticks/s |
| Dirty merge and immutable publication on simulation thread | ≤2 ms typical; ≤5 ms dense | Reuse pages/slots; accumulate pending changes without blocking on renderer |
| CPU preparation | ≤5 ms typical per tick; approximately 5–15 ms for a dense conversion | Coalesce unpublished work; never hold the render state |
| Render-thread adoption, camera and submission | ≤1–2 ms per frame | Adopt only ready, bounded work; draw the last complete version |
| GPU terrain, shading, life, water, post and handoff | Target ≤10–12 ms per frame at 4K | Measure separately from uploads; reduce redundant shading/overdraw if this fails |
| Uploads and visual compute | ≤2–4 ms per camera frame, including dense updates | Stage over several frames; keep complete old resources visible |

These are overlapping CPU/GPU budgets, not quantities to add across threads. A representative 4K GPU allocation is 3 ms terrain/light, 3 ms life, 3 ms water, and 2 ms post/handoff, leaving roughly 3 ms for updates and some margin within 16.7 ms. It is a target decomposition, not evidence that the current shaders meet it. The dense 108 MiB case can consume nearly all update headroom on the slower assumed link. Compact soil runs, typed updates and bounded geometry generation matter. A sustained 120 fps requires a separate ≤8.3 ms result; this review establishes no such result.

Raw GPU fields can stay small: 32 MiB materials, 4 MiB occupancy bits, 128 MiB for two R16 water versions, 32 MiB wetness, and roughly 25 MiB for two plant tables. Add hierarchy, lighting and changed-page staging. Budget roughly 0.3–0.6 GiB for these, then explicitly budget meshes, rigs and acceleration structures. Screen targets may dominate at 4K. Aim for the stated 6–8 GB whole-app envelope, not an unbounded second full renderer. The previous architecture note reports high per-pixel memory and older timings; it is context, not a measurement of this checkout (`design/render-architecture-2026-10-20.md`, “VRAM target” and “Evidence”).

Comparable work gives concrete precedents, with limits:

| Reference | What it demonstrates and what to borrow |
| --- | --- |
| **Petri Purho, Nolla Games — “Exploring the Tech and Design of Noita,” GDC 2019.** [Official recording](https://www.youtube.com/watch?v=prXuyMCgbTc). Details are also in [Purho's April 2019 interview](https://80.lv/articles/noita-a-game-based-on-falling-sand-simulation), interviewed by Daria Loginova. | Falling-sand simulation uses 64×64 chunks, dirty rectangles marked by activity, and four checkerboard update phases to give workers disjoint write regions. Borrow producer-owned activity tracking and explicit write ownership. This is 2D and does not prove Cubarium's 3D cost or its rendering schedule. |
| **Dennis Gustafsson — “From screen space to voxel space,” Voxagon, 17 October 2018.** [Author's post](https://blog.voxagon.se/2018/10/17/from-screen-space-to-voxel-space.html). | His pre-release voxel-engine work maintains a compact GPU world-space shadow volume, clusters changed regions, and uses occupancy mip levels for traversal. He explicitly notes the CPU cost of rasterizing large moving objects into that volume. Borrow resident GPU data and regional updates, while avoiding global organism restamping. This describes the 2018 technique, not every detail of current Teardown. |
| **Mikola Lysenko — “Meshing in a Minecraft Game,” 0 FPS, 30 June 2012.** [Author's article](https://0fps.net/2012/06/30/meshing-in-a-minecraft-game/). | Cache meshes between geometry edits. Balance mesh quality against update latency; a quick mesh can be replaced by a better one built later. This suits terrain. It does not justify remeshing terrain for changing water or plant colour. |
| **Keenan Crane, Ignacio Llamas and Sarah Tariq — “Real-Time Simulation and Rendering of 3D Fluids,” GPU Gems 3, chapter 30, 2007.** [Full chapter](https://developer.nvidia.com/gpugems/gpugems3/part-v-physics-simulation/chapter-30-real-time-simulation-and-rendering-3d-fluids); [author's page and videos](https://www.cs.cmu.edu/~kmcrane/Projects/GPUFluid/). | Fluid fields live on the GPU and feed rendering there, integrated with rasterized scenes. Borrow this direct path for visual field derivation. Its solver, resolutions and physical model differ from Cubarium; its frame rates cannot be extrapolated to this world. |

The three best starting references are Purho for marking work at its source, Lysenko for retained terrain geometry, and Crane/Llamas/Tariq for GPU-resident fields. All linked sources exist and were checked for this review. The recommendations in this note are a synthesis, not claims that those games implement this exact pipeline.

Migration should make the camera playable before replacing representations:

| Step | Concrete change and proof | Pictures/s bought; remaining risk |
| --- | --- | --- |
| **1. Separate preparation ownership from drawing.** | Extract the existing packer's CPU preparation into producer-owned state. Publish an immutable prepared packet; keep GPU state owned by the presenter. Move mesh classification/preparation out too, or leave that packet unapplied until it is ready. Bound upload adoption and GPU build slices. Exercise live rain at 512² with continuous camera movement. | Target 60+ newly rendered camera pictures/s using the last complete world, even if world publications remain near the reported 0.5/s. This is a target, not a measured gain. Risks: torn generations, reused buffers, and moving the same long operation from a mutex into the presenter or GPU queue. |
| **2. Remove unused feed work and add typed water/soil publication.** | Opt the GPU app out of the legacy feed unless a consumer requests it. Extend write-time journals, carry dense tiles when needed, and bypass plant/terrain reconstruction on water-only changes. Continue using the current water compute/raster passes. | Keep the camera at 60+; target 10–20 fresh water states/s, then 20 as publication fits the tick budget. Feed opt-out alone has no guaranteed camera-fps gain while step 1's coupling remains. Risks: missed mutation sites, soil dependencies, and consumers silently depending on feed data. |
| **3. Separate organism instances from the voxel pack.** | Publish animal poses independently. Replace global plant gathering with ID-based instances, shape versions and shader transitions; retain shadow occupancy as a separate derived channel. | Target 60+ motion pictures/s from 20 pose states/s, without jumps caused by vegetation packing. Risks: visual parity, wrap interpolation, disappearing IDs and changed light attenuation. |
| **4. Bound remaining GPU work and memory.** | Measure the now-busy GPU. Improve culling, visual compute, water build batches and screen-buffer lifetime only where timings require it. Preserve existing meshes, handoff and shaders where they fit. | Sustain 60+ at the required 4K views. Pursue 120 only after measured end-to-end frames fit 8.3 ms. Risks: water surface capacity, overdraw, expensive views and visible LOD transitions. |

Step 1 is the smallest architectural proof, not a one-line `try_lock` change. Skipping a locked presenter would still skip pictures. Initially drawing the resident world while preparation runs is a useful isolation check, but acceptance must include resumed world updates under rain. Otherwise the experiment has proved only a static-scene frame rate. Feed opt-out is a small improvement that can ship alongside this work; it does not establish the new ownership design by itself.

Use a short, bounded worst-case check after pipeline warm-up: the actual 512² rainy world, approximately 200,000 stands and 1,000 animals, a moving camera, and both normal and broad views. Record simulation tick rate; snapshot publication age; pack/adoption times; bytes and dirty counts by channel; CPU lock waits; GPU stage times; and newly displayed frame IDs with camera versions. Measure displayed frame intervals and input-to-shown-camera latency, not Godot callback count. Keep these in explicit development tools/logs.

The first success criterion is a continuously responding camera while slow world updates complete. The next is fresh 20 Hz world state with roughly one-tick motion interpolation and bounded publication age. Removing all discovery scans will not guarantee 20 Hz ecology if simulation alone exceeds 50 ms. Conversely, a slow simulation must never again make the camera wait for its next packed world.
