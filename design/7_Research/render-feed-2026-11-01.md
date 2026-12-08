---
design_status: exploration
last_reviewed: 2026-11-01
---

# RENDER-FEED: how a world that changes everywhere should reach the GPU

Research note for Wrysk, written 2026-10-31 for 2026-11-01. It recommends; it decides nothing.
Nothing was built or run for it. "Measured" always cites a run; every other number is an
estimate and says so.

World 5 throughout: 512 × 256 × 512 cells of 0.125 m. N = 67,108,864 cells, 262,144 columns,
131,072 bricks of 8³, 16,384 mesh chunks of 16³, about 150,000 stands and about 1,100 animals.

It builds on, and does not repeat:
- the render audit at code 24920663:
  `/tmp/claude-1000/-home-wrysk-wryskware-cubarium/56f0ddde-1404-4e20-9b6c-1aba0e4e77ad/scratchpad/render-audit/cubarium-render-audit.html`
  (the problem register P-01 to P-39 is cited by number), and its code maps in the same
  scratchpad's `audit/` folder;
- `/home/wrysk/wryskware/cubarium/design/7_Research/astra-render-rethink-2026-10-31.md` (Astra's
  five-part design, its byte table and its frame budget);
- `/home/wrysk/wryskware/cubarium/design/7_Research/render-map-2026-10-31.md` (before the split);
- `/home/wrysk/wryskware/cubarium/design/7_Research/voxel-engines-2026-10-19.md` (Minecraft, Veloren);
- `/home/wrysk/wryskware/cubarium/design/7_Research/gpu-water-scoping-2026-10-31.md` (options C, D, A).

---

## Summary (one screen)

**The mental model.** Every renderer answers four questions for each kind of thing it draws:
1. **Discovery:** who knows what changed?
2. **Translation:** who turns the sim's numbers into picture bytes?
3. **Transport:** how many bytes cross to the GPU?
4. **Derivation:** who builds the rest (light, shade, meshes, surfaces) from those bytes?

A game city answers "the CPU, for a few hundred moved objects; a few KB; the GPU does the rest".
Cubarium today answers "the CPU rediscovers it, the CPU translates every dirty cell, about 2 KiB
per touched brick crosses, and the CPU derives most planes". The sim already knows what it
changed (the water, soil and terrain journals). And the GPU could translate the whole world
faster than the CPU translates a dirty corner of it:
- **measured:** the CPU compose takes 36–88 ms p50 for 39,000–85,000 dirty cells;
- **estimate:** a GPU pass that writes all 67 M texels takes about 0.5–1 ms on the 5080.

**Is the scene modelled wrong?** Partly. The ecology really does change a little everywhere,
every tick. That makes Cubarium a simulation game, not a city, and Wrysk's "only the players
move" intuition doesn't hold here. What is wrong is where the work sits. Today the CPU owns a
complete composed copy of the picture: a 256 MiB texel master, a 256 MiB presenter twin and a
512 MiB water mirror. It keeps that copy correct by diffing it every pack. Simulation games that
scale don't do that:
- some keep render work bounded by the screen: The Powder Toy redraws the window and uploads it;
- some keep it bounded by active regions: Noita's 64 × 64 chunks with dirty rectangles.

Cubarium's free camera, ray-traced sun and volume shading need a world-sized GPU picture. So the
scalable choice is to keep that picture **on the GPU, fed by change lists**, and let the GPU
translate and derive.

**Recommendation: a GPU-resident world fed by the sim's journals.**
- The GPU keeps the picture's raw channels (material and part, water byte, pore byte, style).
- Each tick it receives display-precision pages for the bricks the journals name. It writes them
  with a compute pass, then derives the touched bricks, columns and planes itself.
- Plants and animals become instance records (Astra's step 3).
- Fields that change a little everywhere are handled two ways:
  - soil wetness travels as its compact per-run form at a lower rate, and the GPU expands and
    eases it;
  - free water travels as journal pages at the tick rate, or, if water moves to the GPU
    (option D), never travels at all.
- The CPU keeps the authoritative world for the sim, saves and queries. It never keeps a second
  composed copy of the picture.

**Staged path.** Each stage ships alone and is measured by the RB bench's world versions/s,
pack p50 and copy ms:
- **S1 GPU apply.** The pack sends channel pages, not composed texels, and the GPU writes them.
  Deletes the CPU compose and diff, the 256 MiB master, the 256 MiB front twin and the
  whole-volume slicing.
- **S2 Journal feed.** Encode water and terrain pages and pose records at the tick boundary,
  straight from the live world; send soil compactly at 2–5 Hz. Deletes the snapshot copy of
  free water, soil and pore, the 512 MiB Mirror and the pore pass.
- **S3 Instances.** Plants and animals become stable-ID records. Deletes plant stamping into
  texels, global renumbering, the style table and the plant-step burst.
- **S4 GPU planes.** Roof, sky, canopy and glow are built on the GPU. Deletes the plane copies
  in packets, the CPU canopy and glow, and the CPU sky bake in the app.
- **S5 (optional) GPU water, option D.** Deletes the water channel from the feed.
- **S6 (optional) GPU meshing.** Only if colony digging makes CPU remeshing hot.

**What would change it** (section 7). The thresholds are per channel, per tick:
- below about 50,000 changed cells, anything works;
- from a few thousand dirty bricks upward, pages beat records;
- past about 16,000 dirty bricks (an eighth of the bricks) sustained in one channel, that
  channel's computation should move to the GPU rather than be sent;
- past about 64 MB a tick in total, the feed itself becomes a CPU and queue cost.

---

## 1. What scales with what

"Per tick" means per world version: 20 a second at most, and 3–5.5 today. Bytes are the
CPU-to-GPU transfer.

| | Per-tick CPU work | Bytes per tick | GPU work |
|---|---|---|---|
| **(a) Game city** (Unreal, Unity) | ∝ objects that moved: write their transforms and bounds | ∝ moved objects × ~100–200 B; kilobytes. Static geometry went up once at load or stream-in | ∝ screen pixels (Nanite: pixels plus visible clusters); light caches update a budgeted amount a frame |
| **(b) Falling sand** (Noita, The Powder Toy) | sim ∝ active chunks (Noita) or all particles (TPT); render prep ∝ the screen | ∝ the screen: TPT uploads its whole window texture each frame, about 1 MB at 612 × 384 × 4 B | trivial: one textured quad |
| **(c) Cubarium today** | snapshot copy on the sim thread 15–36 ms (measured); pack p50 137–187 ms (measured). The pack splits into ∝ dirty cells (compose 36–88 ms) and ∝ the whole world (pore 17–21 ms over 146–206 k columns, ground marks 8–10, vines 5–6, wet-bit scan of 1 M words, stand loop about 10). Plant steps burst to 0.6–1 s (P-05) | ∝ touched bricks × 2 KiB, plus whole 64 MiB roof or sky planes on digs and bakes (P-03), plus the whole 256 MiB volume past ¼ of the bricks | ∝ pixels for drawing (primary 2.3–2.9 ms at 160 × 90, measured); the CPU meshes touched chunks |
| **(d) Proposal** | ∝ true changes: encode journal-named bricks into pages, and changed stands and animals into records. Target ≤ 2–5 ms a tick, split across the sim pool (estimate) | ∝ true changes at display precision: about 0.1–10 MB a tick (estimate, section 3) | ∝ pixels, plus derivation ∝ touched bricks and columns: about 0.3–3 ms a tick (estimate, section 4) |

Sources for (c): the audit's sections 6, 7 and 14, and the RB-PACK live bench
(`/home/wrysk/wryskware/cubarium-rb-pack/runs/rb-pack-bench/summary.json`).

Three things set Cubarium apart from (a) and (b):
- **The world is the scene.** A city's static meshes never change, so their cost is paid once.
  Cubarium's soil wetness changes in 56–79 % of all columns every pack: the audit measured
  146,240–205,888 of 262,144. Free water changes along every wet surface in rain. Neither can be
  "uploaded once".
- **The picture is world-sized, not screen-sized.** TPT can redraw the screen from the sim
  because its world is the screen. Cubarium's free camera, the ray-traced sun and the volume
  walks all read a world-sized GPU volume. So the feed has to keep a world-sized GPU picture
  current, and the cost has to scale with what changed, not with the world.
- **Today the translation runs on the slower processor.** Measured: the CPU's compose of
  39,000–85,000 dirty cells takes 36–88 ms, and 85–93 % of those cells come out unchanged
  (P-02). Estimate: the 5080 (960 GB/s spec) can read four 1-byte channels and write all
  67 M RGBA8 texels in about 0.5–1 ms; at 50–100 % of peak bandwidth that is 512 MiB of traffic.

The proposal changes which column each cost lands in:
- discovery moves to the sim's write-time journals, which already exist for terrain, free water
  and soil;
- translation and derivation move to the GPU;
- transport carries display-precision bytes for the journal-named regions, and nothing else.

---

## 2. How others do it (the mechanism)

"Verified" means I read the source this session. "From memory" means a known primary source that
I did not re-fetch. Treat those as weaker.

### Big static scenes with few movers

- **Unreal: GPU Scene.** Primitive and instance data live in persistent GPU buffers. The renderer
  keeps offsets into them for each primitive. `FPrimitiveSceneInfo` documents the instance-data
  and payload offsets "when GPUScene is enabled":
  https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/Renderer/FPrimitiveSceneInfo
  (verified). The rest is from memory of the engine source (`GPUScene.cpp`), not re-verified:
  - when a primitive moves, its ID goes on a dirty list;
  - each frame a scatter-upload buffer carries only the dirty entries;
  - a compute shader writes them into place.

  That is the pattern this note recommends: a change list plus a GPU scatter.
- **Unreal: Nanite.** Karis, "A Deep Dive into Nanite Virtualized Geometry", SIGGRAPH 2021:
  https://advances.realtimerendering.com/s2021/Karis_Nanite_SIGGRAPH_Advances_2021_final.pdf (from
  memory). Geometry is streamed in clusters and culled and rasterised on the GPU, so the cost
  follows the screen, not the triangle count. It is a static-geometry system: it doesn't help a
  world whose contents change every tick. The lesson is the GPU-driven pattern: visible-set
  building and draw lists made on the GPU.
- **Unreal: virtual shadow maps** (verified):
  https://dev.epicgames.com/documentation/en-us/unreal-engine/virtual-shadow-maps-in-unreal-engine
  - "The pages are cached between frames unless they are invalidated by moving objects or light."
  - Moving geometry "will invalidate any pages that overlap its bounding box".
  - VSM keeps "two copies of depth", static and dynamic, so "when the dynamic geometry moves,
    there is no need to redraw the static geometry".

  Lesson: split derived data by how often its inputs change, and invalidate by region.
- **Unreal: Lumen's surface cache** (verified):
  https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine
  - lighting updates on the cached surfaces "are amortized over multiple frames ... throttled to
    prevent hitches";
  - "Fast camera movement will cause Lumen Scene updating to fall behind."

  Lesson: derived light may lag the sim by a few frames, on a budget. That is the right
  trade for Cubarium's canopy, glow and sky.
- **Unity: GPU Resident Drawer and BatchRendererGroup** (verified):
  https://docs.unity.com/en-us/engine/6000.0/manual/analysis/graphics-performance-profiling/in-urp/reduce-draw-calls-urp/reduce-rendering-work-on-cpu/gpu-resident-drawer
  - it "automatically uses the BatchRendererGroup API to draw GameObjects with GPU instancing";
  - it is most effective when "the scene is large" and many objects share a mesh;
  - "If you change or create GameObjects each frame, the GPU Resident Drawer updates with the
    changes."

  BRG keeps instance properties in a persistent GPU buffer that the game updates by range (from
  memory). This is the model for Cubarium's plants: about 150,000 instances of a few dozen
  species-and-growth shapes.

### Voxel engines

- **Minecraft (Java) and Sodium.** Light is computed on the CPU and stored as 4-bit values per
  section. Terrain is meshed per 16³ section with light baked in, and a block change remeshes
  the section and its edge neighbours (voxel-engines note, §1).
  - Sodium (https://github.com/CaffeineMC/sodium; the README says nothing about this, verified)
    meshes sections on worker threads and packs the meshes into shared region buffers drawn with
    multi-draw (from memory of the source).
  - Lesson: CPU meshing works when changes are rare and local, as terrain edits are. It is the
    wrong tool for water and wetness, which change everywhere.
- **Veloren** (read from source, voxel-engines note, §2):
  - one `TerrainChanges` record a tick drives every consumer;
  - `skip_remesh` skips remeshing when opacity, liquidity, glow and sunlight are unchanged;
  - light is baked at mesh time, and its own TODO calls neighbour remeshing for sunlight
    "conservative".
  - Lesson: one change record a tick, plus a "does this consumer care?" test per channel.
- **Vintage Story** (verified, https://wiki.vintagestory.at/Modding:Render_Stages):
  - a separate `tesselateterrain` thread takes dirty chunks from a request queue;
  - a dirty block retessellates its whole chunk;
  - finished meshes go through a completion queue to the main thread, which swaps them into pooled
    GPU buffers.

  It is the same pattern as Sodium, and close to the one Cubarium's pack thread now has for
  terrain meshes.
- **Teardown.** Gustafsson's 2018 post (verified,
  https://blog.voxagon.se/2018/10/17/from-screen-space-to-voxel-space.html):
  - the world-space shadow volume is bit-packed (about 292 MB with mips);
  - each object is rasterised into it on the CPU "continuously";
  - changed regions go up with `glTexSubImage3D`;
  - he groups moving objects and sends "updates in larger chunks where they are needed";
  - for large objects "this can be rather slow".

  A frame teardown of the shipped game (verified,
  https://juandiegomontoya.github.io/teardown_breakdown.html) finds a 1252 × 128 × 1252 world
  volume packing 2 × 2 × 2 voxels a byte, with three mip levels, and per-object 3D textures with
  a palette. That teardown doesn't show how edits are uploaded.

  Lesson: a resident GPU volume with regional updates works when the CPU's per-change work is
  small. Gustafsson names the cost of CPU rasterisation, the analogue of Cubarium's stamping.
- **GPU-first voxel engines.**
  - **Aokana** (Fang, Wang and Wang, 2025, verified, https://arxiv.org/html/2505.02017v1):
    shallow sparse voxel DAGs in 256³ chunks, streamed by a CPU-side octree, about 6 ms a frame
    at 64K resolution on an RTX 3060 Ti. But "our implementation does not support runtime
    modification of voxels". Compressed DAGs suit static worlds and are the wrong fit for a
    world that changes every tick.
  - **Gabe Rundlett's gvox_engine** keeps its chunked world in a persistent GPU allocator and
    does generation and model voxelisation as GPU task graphs. The source is a third-party
    summary (https://deepwiki.com/GabeRundlett/gvox_engine), so it is weak; the primary repo
    wasn't read.
  - **John Lin's** public posts (https://voxely.net/blog/the-perfect-voxel-engine/, verified)
    don't describe his GPU update path.
  - Lesson from this family: dense or bricked GPU-resident volumes with GPU-side generation and
    edits are normal. Compressed DAGs aren't, while the world changes.

### Simulation games whose whole world changes

- **Noita.** The world is split into 64 × 64 chunks. "Each chunk keeps a dirty rect to indicate
  which pixels need to be updated." Source: Purho's interview,
  https://80.lv/articles/noita-a-game-based-on-falling-sand-simulation/ (verified); the GDC 2019
  talk is https://www.youtube.com/watch?v=prXuyMCgbTc. Neither source I read says how pixels
  reach the GPU.
  - Lesson: whoever writes the data marks the dirty region; the renderer never searches for it.
- **The Powder Toy** (verified in the source, https://github.com/The-Powder-Toy/The-Powder-Toy):
  `Renderer::render_parts` draws every particle into a CPU pixel buffer each frame.
  `blit()` calls `SDL_UpdateTexture(sdl_texture, nullptr, vid, ...)` on the whole window
  (`src/PowderToySDL.cpp:106-113`).
  - Lesson: when the world is the screen, upload the screen. Cubarium's world isn't.
- **Timberborn** (verified, https://www.gamedeveloper.com/design/deep-dive-timberborn-s-water-mechanics):
  - water is "virtual pipes" between tile columns, calculated "between simulation ticks (every
    couple hundred ms)", while "the visuals need to be rendered continuously";
  - the article doesn't say whether the sim runs on the CPU or the GPU, or how data reaches the
    renderer.
  - Lesson: a few-Hz sim behind continuous, eased visuals is accepted in a shipped colony game.
    The same applies to soil wetness here.
- **Factorio** (verified, https://www.factorio.com/blog/post/fff-251):
  - sprites batch into a fixed-size vertex buffer: "keep adding to until it is full", then unmap
    and "send all the queued draw calls at once";
  - about 25,000 sprites at full zoom-out;
  - the CPU walks visible entities each frame (from memory), so render work follows the view, not
    the factory.
  - Lesson: a persistent mapped buffer that is filled and flushed in big batches. That is
    Cubarium's `UploadRing`.
- **Dwarf Fortress (Steam).** I found no primary source on the Premium renderer
  (https://dwarffortresswiki.org/index.php/Premium only says it "introduced a new rendering
  engine"). Classic DF fills a screen-sized tile buffer each frame from the visible z-level (from
  memory). If that holds, it is screen-bounded like TPT. Unverified.

**The pattern across all of them.** Static data goes up once. Changes are marked by whoever
writes them. The cost to the renderer follows the changes or the screen, never the world.
Derived lighting is cached on the GPU and updated by region on a budget, and may lag. Cubarium
breaks this in two places:
- its renderer rediscovers changes by comparison;
- its CPU owns world-sized derived copies (texels, planes, classes).

---

## 3. Moving bytes in wgpu (Cubarium is on wgpu 30.0.1)

**The four ways** (docs.rs/wgpu `Queue` and `util::StagingBelt`, verified):
- **`Queue::write_buffer` and `write_texture`.** "Data will be immediately copied into staging
  memory." On native, "the staging memory will be a new allocation", released after the next
  submit, and the copy runs "just before the explicitly submitted commands" of that submit.
  That costs one CPU memcpy plus an allocation per call. It is fine for a few MB a tick, and
  wasteful for many small writes.
- **`write_buffer_with`.** It returns a staging view you write into directly, which "may allow you
  to skip one allocation and one copy". Write it, never read it.
- **`StagingBelt`.** It reuses chunked `MAP_WRITE` buffers, sub-allocated, for "many buffer
  writes". Size a chunk to 1–4 × a submission's data. `allocate()` can stage for textures too.
- **Your own mapped ring.** Cubarium already has one: `UploadRing`
  (`/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend/upload.rs:104`). It holds
  `MAP_WRITE | COPY_SRC` slots mapped at creation, with one-shot spill buffers past a slot's end,
  and `#![forbid(unsafe_code)]`. The audit sizes it at 2 slots of about 25 MiB (P-34).

**Scatter-apply with a compute shader.**
- Upload a change list into a storage buffer: records of (cell index, value), or pages of
  (brick id, 512 bytes of one channel). Dispatch one invocation per record, or one workgroup per
  page.
- The texture problem: a compute shader can't write one byte of an `Rgba8Uint` texel. WebGPU
  storage writes are whole texels, and read-write storage textures are limited to a few 32-bit
  formats in core WebGPU.
- The clean shape: keep the picture's texels in a **storage buffer of u32 words in brick order**,
  one word per cell, the same bytes as `VoxelTexel`.
  - A page kernel for one channel writes its byte lane. The workgroup owns the brick's 512 words,
    so no atomics are needed.
  - A GPU-side `copy_buffer_to_texture` then moves the touched bricks into the existing 3D
    texture, so every shader stays as it is. Later, shaders can read the buffer directly and drop
    the texture copy.
- Records beat pages until about 1/8 of a brick's cells change: 64 records × 8 B = 512 B = one
  1-byte page. Above that, send the page.

**PCIe.**
- **Ceiling:** PCIe 5.0 × 16 is about 63 GB/s each way, theoretical. No measured wgpu figure for
  this desktop was found.
- **Local measured floor:** the September CUDA trial moved the terrarium's f64 water grid up and
  down every tick, 2 × 12.6 MB, in 3.7 ms pinned (gpu-water-scoping §0). That is about 6.8 GB/s
  with a sync in the loop.
- **Planning range:** 10–25 GB/s effective, estimate; Astra used 8–16 and the water note used 25.
- wgpu exposes one queue, so copies run in line with the frame's work. Transport costs GPU-queue
  time as well as bus time.

**64 KB a tick against 64 MB a tick** (20 ticks a second; estimates):

| | 64 KB a tick | 64 MB a tick |
|---|---|---|
| bandwidth | 1.3 MB/s | 1.28 GB/s |
| DMA time a tick at 10–25 GB/s | 3–6 µs | 2.6–6.4 ms, which at 3 frames a tick is about 1–2 ms of every frame's queue |
| CPU to fill the staging memory | ~10 µs | ~5–10 ms of one core a tick, writing 64 MB into write-combined memory, before any compose work |
| verdict | free; the submit overhead (tens of µs) dominates | possible, but it eats a core and most of Astra's 2–4 ms per-frame update budget |

For scale:
- all 1,100 animal poses at 64 B are 70 KB;
- all 150,000 plant records at 64 B are 9.6 MB, so even re-sending every plant is fine at a few Hz;
- one whole 1-byte channel plane is 64 MiB.

Whole-plane sends belong on loads and rare events, not on ticks.

---

## 4. Each derived plane: can the GPU build it from a resident world?

GPU costs are estimates from the 5080's 960 GB/s (spec) and the work sizes; none was measured.
The derived data must stay the ecology's model where it already is one:
- the sky plane "may shade more finely than the model's sky fan, never differently"
  (`/home/wrysk/wryskware/cubarium/crates/cubarium/src/sink/gpu/light.rs:6-8`);
- canopy shade follows the flora shade model (`light.rs:13-19`).

| Plane (today) | Built from | Today | On the GPU | Rough 5080 cost at World 5 |
|---|---|---|---|---|
| **Texels** (RGBA8: material bits 0–1, part 2–4, glyph 5–7; water byte = √fill; pore byte; style index; `crates/cubarium-gpu/src/voxel.rs:716-726`) | material, free water, pore, stamps | CPU compose of dirty cells and a diff, 36–88 ms p50 (measured); a 256 MiB master plus a 256 MiB twin | page kernels per channel (section 3); no diff needed | whole world 0.5–1 ms; 10,000 touched bricks (7.6 %) about 0.05–0.1 ms |
| **Roof** (roof gap per cell, `roof_table`, `crates/cubarium/src/sink/gpu/voxel.rs:4133`) | material | CPU column patch on digs, then a whole 64 MiB plane copied into the packet (P-03) | one invocation per column, top-down over 256 rows; on edits, only the edited columns | whole about 0.1–0.2 ms; a dig: microseconds |
| **Sky visibility** (17-ray fan, `RAY_FAN`, `crates/cubarium-voxel/src/world.rs:14`) | material only | GPU bake exists (SKY-PLANES, `crates/cubarium-gpu/src/wgpu_backend/sky_bake.rs`), byte-identical to the CPU, then read back to the CPU; CPU fallback | keep the bake but keep the plane on the GPU, with no read-back; local re-bake of the dig's cone | **measured:** the first sky plane took 16.7 s on the CPU against 0.8 s on the GPU for 640 × 128 × 96, and 123.6 s against 5.2 s for 512 × 128 × 512 on the 5080 (bounded, waited submits; merge d1876715's A/B); a re-bake after a dig took 0.1–0.3 s (`/home/wrysk/wryskware/cubarium/art/gen/runs/sky-planes-2026-10-20/summary.txt`). **Estimate** for World 5: 10–20 s whole as built, about 2× the cells and taller rays. Only open cells beside a solid face are ever shaded, probably a few per column against 256, so a surface-only bake could be about 10× cheaper (needs a count). Terrain-only, so it costs at load and on digs, never per tick |
| **Canopy shade** (4 (cell, transmission) pairs per column, `Canopy`, `light.rs:960`) | stands' foliage discs | CPU, 2–3 ms a pack after RB-PACK (measured); 28 ms before | from plant instance records (S3): scatter each stand's disc into columns as fixed-point optical depth per height band, then keep the 4 strongest steps per column; or rebuild whole on any change | about 150,000 discs × tens to hundreds of columns ≈ 5–30 M atomic adds: about 0.3–1 ms whole |
| **Glow** (quarter resolution, 128 × 64 × 128 = 1 M cells, `GLOW_CELL` 4) | emitter list, solid terrain | CPU build, plus a glow ease of 4 ms a pack (measured) | inject emitters, then a few propagation passes masked by solid; ease on the GPU against frame time | < 0.2 ms |
| **Plant lists, stand styles** (`PlantTracker`, the u16 style table) | stands | CPU: change-only gather plus a global renumber of every plant cell (P-06); bursts of 642 ms–1 s (P-05); a 65,535 style cap (P-27) | stable-ID instance records; colour, fullness, wilt and fades become per-instance shader parameters; occupancy for the sun and picks stamped on the GPU from the records | records: µs; GPU stamp of plant occupancy into touched bricks about 0.1 ms |
| **Classes and meshes** (`Solid`, 1 B a cell; chunk greedy meshes; RTX stop geometry; `mesh_core/mesher.rs`) | texels: terrain **and stamped plant and animal cells** (`GLYPH`, `STOP`) | CPU on the pack thread, ≤ 8 threads; any plant stamp change remeshes its chunk | after S3, classes depend on terrain only, so CPU meshing runs only on digs, from the sim's material and edit log. GPU meshing is possible but not needed yet | CPU per chunk well under 1 ms (estimate); a GPU option is S6 |
| **Brick hierarchy** (l1 4³, l2 16³ occupancy, `R32Uint`) | texels | already GPU-patched by regions; past 64 regions, rebuilt whole (P-23) | a reduction over touched bricks with no region cap | whole about 0.1 ms |
| **Water surfaces** | water volume | already built on the GPU by dirty chunks (RC-WATER, `mesh_core/water.rs`) | unchanged; fed by the water channel | as today |

Every row's inputs are already on the GPU after S1–S3. In steady state the derivation is a few
small passes a tick, about 0.3–3 ms of GPU time a tick (estimate), which is 0.1–1 ms a frame at 3
frames a tick. Astra's 4K budget keeps about 2–4 ms a frame for updates and visual compute.

---

## 5. Fields that change a little everywhere

There are three options, and the right one differs by field.
- **Display precision only.** The sim's f64s change every tick. The picture's byte changes far
  less often, and most "dirty" cells keep their byte: 85–93 % unchanged (P-02, measured). Filtering
  by byte equality on the CPU needs a CPU copy of the previous bytes, which is exactly the mirror
  this note wants gone. **Don't filter on the CPU.** Quantise at the source, send the
  journal-named pages, and let the GPU write them. Unchanged bytes cost a few MB of bus a tick and
  nothing else.
- **A lower rate.** Applies where the eye can't see 20 Hz and the picture eases anyway, since
  "glowy things should never change brightness discontinuously" (`design/renderer-look.md`, "Effects").
  and app look). Timberborn runs water every couple of hundred ms with continuous visuals, and
  Lumen amortises light over frames (both verified, section 2).
- **Compute it on the GPU.** Applies where the GPU already holds every input.

| Field | Recommendation | Why |
|---|---|---|
| **Free water** (water byte) | Journal pages at the tick rate while water stays on the CPU: quantise at encode, 512 B per dirty brick. With GPU water (gpu-water-scoping option D or A), the picture reads the GPU state in place and nothing travels | It is the most visible motion (falls, filling). Estimate: dry about 170,000 changed cells (water note §2), a few thousand bricks, about 1–3 MB a tick; rain 4,000–12,000 bricks (render-map §6), about 2–6 MB a tick |
| **Soil wetness** (pore byte) | Send the compact per-run soil form (fill per bucket run, display precision) at 2–5 Hz; the GPU expands runs into the per-cell pore byte and eases toward it. Not per cell, not per tick | It is dense: 56–79 % of columns every pack (measured). It changes slowly. Expanding it per cell on the CPU is today's 17–21 ms pore pass. Payload size is unknown (needs the bucket count, `mem_audit`); the whole soil slot store is ≥ 36 MiB in sim precision, and display bytes per run would be far smaller |
| **Sky light** | Terrain-only: GPU bake at load, local re-bake on digs, never sent | Measured costs in section 4 |
| **Canopy shade, glow** | GPU, from instance and emitter records, rebuilt or eased on the GPU | Inputs are records, not fields |
| **Sun** | Already GPU (RTX TLAS over chunk meshes) | — |

What others do with such fields:
- Minecraft and Veloren compute light on the CPU and bake it into meshes, then remesh on change.
  That is the pattern to avoid for fields that move everywhere.
- Unreal caches derived light on the GPU and lets it lag on a budget (Lumen, VSM).
- Teardown keeps a GPU volume and uploads changed regions.
- Simulation games tick slowly and render continuously.

---

## 6. Recommendation

### Target

```text
sim (CPU, authoritative, unchanged)
  journals: terrain edit log, FreeWater bricks, soil columns, flora/fauna marks
      │  at the tick boundary, on the sim pool: encode pages + records (display precision)
      ▼
feed packet (immutable, versioned, base-checked; merges by union like today's absorb)
      │  presenter writes it into the UploadRing slot; bounded bytes per frame
      ▼
GPU (presenter owns): apply kernels → raw channels / texel words
      → derive touched: texel copy, roof cols, brick hierarchy, water surfaces,
        plant occupancy, canopy, glow; sky on terrain edits
      → draw (unchanged passes), instances for plants and animals
```

- **The CPU keeps:** the sim; saves; queries; picks against the sim; CPU terrain meshing on digs;
  the journals; the old CPU compose as the **oracle** (texels read back from the GPU for touched
  bricks against `texel_of` plus `overlay`, the pack oracle's job today).
- **The CPU drops** (by S4): the texel `master` and its twin (512 MiB), the `Mirror` (512 MiB
  f64), the snapshot copies of water, soil and pore, the planes in packets, the canopy, the glow,
  the sky in the app, the plant renumbering and the style table.
- **Freshness:** world versions approach the sim tick rate. The audit's P-38 sets the ceiling:
  9.5–15 ticks a second today.
- **Unchanged:** the camera never waits on the world (RB-UNTANGLE stays), the hand-over protocol
  (base check, absorb by union) and every draw pass.

### Stages

Each stage ships alone, keeps the picture identical within the oracle's tolerance, and is
measured on the RB bench: world versions/s, pack p50 and mean, copy ms, sim ticks/s and GPU ms of
the new passes. Order the work after the audit's first item: close P-32 and merge rb-pack-3.
**S1 makes the audit's P-02 package (compose waste) unnecessary.** Its dirty-count probe is still
useful as Q7 data.

1. **S1, GPU apply (texels).**
   - The pack still runs from the snapshot, but for each owed brick it sends per-channel pages:
     material and part byte, water byte, pore byte, style. It no longer composes and diffs
     texels.
   - The presenter writes them through the `UploadRing`. A compute pass writes the texel words,
     and touched bricks are copied into the volume texture.
   - **Deletes:** the compose and diff (36–88 ms p50), `Delta.master` (256 MiB), the presenter's
     front twin (256 MiB), the 2 KiB-per-brick texel staging, the whole-volume conversion past ¼
     and its 8-frame 32 MiB slicing (P-34's spill goes with it), and the CPU class reload from
     texels. Classes come from the part channel and terrain.
   - **Measure:** pack p50 should fall by about the compose phase. The GPU apply should stay under
     0.2 ms a frame.
   - **Risk:** the overlay's crown-continuity rule (`Packer::overlay`) decides the part and style
     bytes. It stays on the CPU, emitting the part channel, until S3.
2. **S2, journal feed (no snapshot copy for water, soil and terrain).**
   - At the tick boundary, in parallel on the sim pool, encode:
     - the terrain edit log into material pages;
     - FreeWater journal bricks into water pages, quantised from the live f64;
     - every 5–10 ticks, the compact soil runs;
     - all animal poses, about 70 KB.
   - Stands, grounds and cover still use the copier until S3 and S4.
   - **Deletes:** `SnapshotCopier`'s free-water, pore-brick, soil and material paths (most of the
     15–36 ms on the sim thread, and P-08, P-09, P-10); the pack-side `Mirror` (512 MiB) and its
     `wet_bits` scan; the pore pass (17–21 ms); the free-water phase (6–8 ms).
   - **Measure:** copy ms on the session thread (target ≤ 2–5 ms), sim ticks/s.
   - **Risk:** a missed journal mark shows as a stale picture. FreeWater already makes an unmarked
     write fail to compile (the audit's code map); soil and terrain need the same discipline.
3. **S3, instances** (the audit's step 3, Astra's part 4).
   - Plants become stable-ID records: species, growth shape, position, colour, fullness, wilt,
     fade targets. Shapes are shared meshes with one BLAS per shape for the RTX sun, plus a
     GPU-stamped occupancy for picks and the sun stop.
   - Animals become interpolated pose records.
   - **Deletes:** stand stamping into texels; `PlantTracker` gather and renumbering (P-06); the
     style table and its cap (P-27); the plant-step burst (P-05, 0.6–1 s); stamped glyph faces in
     terrain chunk meshes, so a growing plant no longer remeshes terrain; the "animals before and
     now" compose cells; the stand loop and compare (about 10 ms).
   - **Measure:** pack max, which should lose the bursts.
   - **Risks:** visual parity of the plants (a look call is Wrysk's when anything visibly
     changes); the flora "drawn state changed" mark belongs to the other session's flora work.
4. **S4, GPU planes.**
   - Roof per touched column on the GPU.
   - The sky stays GPU-resident, with no read-back; re-bake the cone on digs.
   - Canopy from instance records; glow from the emitter list; eases on the GPU clock.
   - Ground marks and vines become decal or instance records from flora version marks (needs the
     other session's flora marks).
   - **Deletes:** the roof and sky planes in packets (P-03); `Canopy` on the CPU; `Glow` and glow
     ease; `SkyWorker`'s CPU bake in the app (kept for oracle and fallback); the ground-mark (8–10
     ms) and vine-key (5–6 ms) walks.
   - **Measure:** pack thread busy share, which should be near idle.
5. **S5 (optional), GPU water** (gpu-water-scoping option D).
   - The water state lives on the device and the picture reads it in place.
   - **Deletes:** the water channel from the feed. It is the largest remaining payload in rain.
   - Only if Wrysk wants 1024² worlds or relief for the game's cores. It is the sim's decision
     and needs its own spike first.
6. **S6 (optional), GPU meshing.** Only if colony digging makes the CPU remesh visible in the
   bench (section 7).

What stays on the pack thread after S4: encoding flora records from flora marks. That could
move to the sim pool, and the thread could be retired.

### Risks to name

- **The LED cube display shim and the fixed renderer.** The cube and the Tachyon panel keep the
  fixed renderer (`design/archive/direction-2026-12-08.md`, "One app renderer"). If they share `Packer`'s compose, keep
  the CPU compose for them. Their worlds are tiny: the September measurement packed a 128 × 48 × 24
  world in 1.03 ms (`/home/wrysk/wryskware/cubarium/design/7_Research/voxel-gpu-render-2026-09-17.md`).
  That path is also the oracle, so it isn't dead code. The shim's own contract
  (`~/vuzic/led-cube-shim`) wasn't read for this note: check it before S1 touches shared packer
  code.
- **Tachyon, if it renders.** Its lit tier already draws at 3.7 fps (hosts memory), so it should
  stay on the CPU-composed fixed path. The new compute kernels are desktop-only.
- **eidolon's RTX 3070** (driver 615.78): render-core compute shaders crash its compiler
  (CORE-3070). New kernels may too. Keep the CPU path as the fallback and compile-test there early.
- **wgpu limits.**
  - The device already asks for the adapter's `max_buffer_size` and
    `max_storage_buffer_binding_size` (`/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend.rs:399-400`).
  - A 256 MiB texel-word buffer needs a binding over the WebGPU default of 128 MiB. That is fine
    on NVIDIA and unknown on the 3070 and Tachyon.
  - At 1024² (1024 × 256 × 1024 cells) the texel words are 1 GiB, against the 4K VRAM envelope
    of 6–8 GB.
  - wgpu's single queue means apply and derive work sits in line with frames, so budget it per
    frame, as the audit's per-frame bounds do.
- **Save and load.** No change to saves: the CPU world stays authoritative. Loads get cheaper:
  the first upload is the raw channels (about 256 MiB, about 10–30 ms of DMA) plus whole-world
  derive passes (a few ms), not today's CPU `fill_full` over N on the session thread (P-25).
- **The oracle tests.** They change subject: a GPU apply against a CPU full compose, by read-back
  of touched bricks. The oracle must not share code with the apply (P-31's lesson). The
  open P-32 ("the sky planes never arrived") must be closed first.
- **Fades and "nothing pops".** Fade clocks, colour fades and glow ease move to the GPU as
  time-based eases toward targets. The behaviour must stay the same.
- **Picks.** Pick against what is on screen (P-20): the GPU's own probe of the frame, plus
  instance IDs.

---

## 7. Which change counts would change the recommendation

The parallel job counts changed cells per layer per tick on World 5. These are the thresholds
that matter. They are per channel, per tick, at 20 ticks a second, and all are estimates from
sections 3 and 4.

| If the count is… | then… |
|---|---|
| **All channels together < ~50,000 changed cells** (< 0.1 % of N), journals tight (dirty ≈ changed) | Any design works: < 0.5 MB a tick. The GPU move then buys mainly the deleted discovery walks and the 1 GB of CPU copies, not transport. The audit's CPU work order alone might reach 20 versions/s. |
| **Dirty bricks per channel: a few hundred to ~16,000** (up to 1/8 of the bricks) | The recommended regime: pages, 0.25–8 MB a tick per 1-byte channel. |
| **Within a brick, > ~64 of 512 cells change** | Send pages, not records. |
| **< ~10 % of journal-dirty cells really change their display byte** | Fine while the bytes stay under ~16 MB a tick. Above that, tighten the journal to 4³ bricks or columns before adding any CPU byte filter. |
| **One channel > ~16,000 dirty bricks a tick, sustained** (rain water or a flood) | 8 MB+ a tick for that channel. Past ~32,000 bricks it is a whole 64 MiB plane a tick. Move that channel's computation to the GPU (water: option D), or lower its rate. Don't stream it. |
| **Pore columns changed > ~50 % of columns** (today 56–79 %, measured) | Send the compact soil form whole at 2–5 Hz (recommended). If it falls under ~10 %, per-column records at the tick rate become cheaper. |
| **Stands whose drawn state changes: < ~2,000 a tick typical, bursts of ~25,000** (the plant step remade 25,877 plants) | Instance records cost ≤ 1.6 MB even in a burst. The CPU cost is in deciding what changed, which is why the flora mark matters. |
| **Terrain cells edited > ~50,000 a tick sustained, or > ~100 chunks remeshed a tick** (colony digging) | CPU remeshing starts to show (estimate: several ms a tick). Consider GPU meshing (S6). Below that, keep the CPU mesher. |
| **Total bytes a tick > ~16 MB** | Write straight into the mapped `UploadRing` from the encoder; skip the `write_buffer` double copy. |
| **Total bytes a tick > ~64 MB sustained** | The design is wrong for some channel: it belongs on the GPU or at a lower rate (section 3's table). |

The count most worth having from the parallel job: **journal-dirty bricks against
display-byte-changed cells for free water and pore, dry and in a downpour.** These two channels
decide whether S2 alone is enough, or whether water has to live on the GPU (S5) for the picture
as well as for the sim.

---

## 8. What I could not verify

- Unreal GPU Scene's scatter upload, BRG's persistent-buffer update, Sodium's buffer arenas,
  Factorio's visible-entity walk and classic DF's screen buffer are from memory. The pages I
  fetched don't state them.
- No measured wgpu upload rate on this desktop: the 10–25 GB/s planning range is an estimate.
- Every GPU kernel cost in section 4 is an estimate from bandwidth. The only measured GPU numbers
  are the sky bakes. One cheap probe would settle the main claim: time a whole-world texel apply
  and a roof pass on the 5090 through labd, then scale to the 5080.
- The soil display payload size (bucket and run count on World 5) is unknown.
- Whether the fixed renderer (cube, Tachyon) shares `Packer`'s compose path was not traced.
- Whether a `wgpu::Buffer` mapped range can be filled from the session thread while the presenter
  owns submission was not checked against wgpu 30's API. The simple path (encoder fills a reused
  `Vec`, presenter writes it) needs no such check.

## 9. Measured change counts (added 2026-10-31 after the note)

**Measured:** RENDER-DELTA-COUNT on World 5 (save at tick 67153), branch `render-delta-count` 85e6cd99,
job `/home/wrysk/wryskware/cubarium/runs/lab/1031-214555-render-delta-count-w5-98f4/run/`
(`render_delta_count.csv`, `summary.log`). 60 dry ticks, a forced shower, 60 raining ticks, no
player edits. "On screen" means that the byte the pack writes for the GPU changed.

| Per tick (median) | Raw value changed | On screen changed | Share of 67 M |
|---|---|---|---|
| Free water | 71,000 cells | 550–580 | 0.001 % |
| Soil wetness (pore) | 318,000 dry / 472,000 rain | 1,100 / 1,800 | 0.002–0.003 % |
| Whole texel image | — | 3,600–4,100 (about 30 KB as a change list) | 0.006 % |
| Glow plane | — | about 10,000 bytes (it animates) | — |
| Stand records | 6–58 | (plant texels 330–360) | — |
| Animals | 6–10 moved | (animal texels about 1,500) | — |

- **What it overturns.** Section 5 and fact 2 of the summary treat soil wetness as dense. Its raw
  values are dense, but under 1 % of the raw changes move a display byte. The soil can travel as
  per-cell display changes every tick: about 1,000–2,000 cells, or 10–20 KB. A compact form at a
  lower rate isn't needed.
  - The work moves to the sim side instead. Something has to compare about 300,000–470,000 changed
    values a tick against the last sent display byte. That is a sub-millisecond pass on the pool, an
    estimate.
- **Spikes.** About every 40 ticks the whole image jumps to about 100,000 changed texels (0.16 %,
  about 0.8 MB): the stands' periodic step. Over a 10-tick window the p95 is about 130,000 texels.
- **Against the thresholds in §7.** Every channel sits far under "pages per dirty brick". The feed
  is a per-cell change list of tens of KB a tick, and transport is not a concern anywhere.
- **Limits.** The shower ran only 3 s, so rain had barely reached the ground. There were no digs or
  builds. Water was the CPU sim's. The glow plane's animation would be computed on the GPU, so it
  would not be sent.
