---
design_status: exploration
last_reviewed: 2026-10-20
decision_refs: []
review_commit: 3fdce1b3
---

# Independent renderer review

The architecture is coherent, but the integration is not yet reliably asynchronous or portable to every device supporting its selected 4× path. Five concrete defects remain: an unnecessary capability requirement, stale attachments across inactive-pass resizes, silent water truncation, and two GPU waits on the presenter path. Four further risks affect shutdown and the next scaling work. **This review is input, not a gate.**

Scope: `e3d04490^1..3fdce1b3`, restricted to the requested GPU source, shaders and GPU sink. The render architecture document was read as intent, including its as-built notes; it remains exploration. All source locations below refer to **3fdce1b3**, not the moving checkout. For readability, `G/` means `crates/cubarium-gpu/src/wgpu_backend/`, `S/` means `crates/cubarium-gpu/shaders/`, and `H/` means `crates/cubarium/src/sink/gpu/`.

Method: pinned-source review and inspection of the independent tests; no build, test executable, GPU run or window was started. Two capacity calculations were checked with a read-only Python calculation. Findings are source-derived, not claimed GPU reproductions. Lore was unavailable; Graft supplied navigation, with evidence verified using `git show`.

The ring's usual shared-buffer reuse is ordered: each frame is submitted before the next frame's queue writes, its image copy belongs to that submission, and the upload slot has a completion flag. I found no concrete overwrite hazard in that ordinary sequence. This does not establish device-loss recovery. The accepted AA/parity misses and the already-assigned whole-world packing and lake-water timing issues are not findings here.

## Ranked findings

### D1 — High: Mesh{4} requires unsupported 8× MSAA

**Locations:** `G/mesh_core.rs:1012–1031`; `G/render_core.rs:189–196,1150–1154`; `H/free_cam.rs:507–512`.

**Failure scenario:** A device supports the selected 4× visibility/depth formats but not 8× for either format. `MeshCore::with_cells` unconditionally checks both `[4, 8]` and returns an error before constructing the mesh. The app's default Mesh{4} therefore fails even though its actual sample count is supported. Turning RTX off does not avoid this check.

**Why tests miss it:** Mesh picture tests run against the available adapter; they do not exercise an adapter capability set with 4× present and 8× absent. RTX-off tests on an 8×-capable desktop do not test this boundary.

**Smallest fix:** Validate the requested sample count when preparing its targets/pipeline. Mesh construction should not require an unused mode. Return a useful error for an explicit unsupported Mesh{8} request while preserving Mesh{4}.

### D2 — High: a pass can retain bindings to abandoned core targets

**Locations:** `G/render_core.rs:1315–1384,1428,1535,1597–1604,1609–1638`; `G/mesh_core.rs:1997–2000,2027–2063`; `G/mesh_core/water.rs:442–499`; `G/render_core/life.rs:624–660`.

**Failure scenario:** Draw Mesh at size A; draw Ray at size B; draw Ray at size A; then return to Mesh at A. The core has replaced its A textures, but the mesh was inactive during both replacements. On return, `rebuilt` is false and its cached attachment size/sample count still matches A. The mesh writes the *old* colour, depth and surface textures while the resolve reads the current ones, producing a stale or incorrect frame.

The same invalidation hole exists for water or life disabled during A→B→A: their cached groups retain old core views, and a one-frame `rebuilt` boolean cannot carry invalidation across an inactive period. Old views remain live through bind groups; this is wrong-resource use, not a claim of use-after-free.

**Why tests miss it:** The async resize test changes dimensions while keeping the same look active (`H/hosted_frame_tests.rs:126–185`). Fresh-core comparisons and simple enable/disable tests do not cover returning to an old size after the relevant pass skipped the intervening allocations.

**Smallest fix:** Give core target allocations a monotonically increasing generation and include it in every dependent attachment key, or invalidate all dependent attachment caches immediately when replacing core targets, including inactive passes.

### D3 — High: water surface overflow silently removes geometry

**Locations:** `G/mesh_core/water.rs:39–40,346–354,529–544,599–604`; `S/rcore_water_pass.wgsl:56–60,85–112`; `S/mesh_water.wgsl:65–70`.

**Failure scenario:** The global buffer has room for `4 × width × depth` quads, independent of height. The builder emits top, bottom and exposed side faces at every water-bearing level. A 16×8×16 fixture with full water in 64 isolated columns at even x/z, each spanning y=1…6 with air underneath, has **1,664 boundary quads against 1,024 slots**. The last 640 reservations are discarded. Which faces survive depends on append order. Tall separated falls and multiple vertically separated bodies can exceed the same bound.

The indirect vertex counter continues increasing after capacity is exhausted; the vertex shader turns excess entries into degenerate triangles. That avoids an out-of-bounds geometry read but neither restores the missing water nor bounds draw work to stored geometry.

**Why tests miss it:** `core_tests/water_raster.rs:111–150` gives its direct builder probe four times the production capacity. Its production-layer check at lines 240–242 verifies that the chosen fixture fits. It never exercises overflow. Both Ray and Mesh use this water builder, so primary parity alone cannot detect this shared omission.

**Smallest fix:** Add an explicit overflow/count result and a bounded complete rendering path: chunked surface buffers or count/allocate/build. Clamp the draw count to stored faces as immediate damage containment, but do not treat clamping as the correctness fix. Surface exhaustion must trigger growth/fallback rather than silently lose geometry.

### D4 — High for interaction: cursor picking makes async frames synchronous

**Locations:** `H/hosted.rs:1373–1392`; `H/free_cam.rs:561–565`; `G/render_core.rs:1804–1848`.

**Failure scenario:** Keep the pointer over the world while orbiting or while the simulation changes. Every successfully submitted frame clears `free_picked`; `present_free` immediately calls `free_surface_at` for the pointer. That allocates a readback buffer, submits a copy behind the frame and calls `device.poll(Wait)` with a ten-second timeout. Thus ordinary hover plus animation waits for the just-submitted GPU frame on the presenter thread, defeating the ring's overlap.

The pick also describes the most recently **submitted** surface, while `free_shown` describes a delivered image. With asynchronous display, they need not be the same camera/frame.

**Why tests miss it:** The ring tests call `free_submit`/`free_poll` directly. They establish image ordering but bypass `Hosted::present_free` and its pointer readback. A correct final image does not reveal this stall.

**Smallest fix:** Copy the requested surface texel into a small per-frame readback slot in the same submission and publish its hit with the delivered frame's camera/tag. Keep the synchronous method for explicit tools.

### D5 — Medium/high during edits: CPU meshing still waits for the GPU

**Locations:** `H/free_cam.rs:499–512`; `H/voxel.rs:3636–3648`; `G/render_core.rs:1162–1167`; `G/mesh_core.rs:1244–1295,1392–1399,424–429`.

**Failure scenario:** A dig or stamped-cell class change takes `sync_meshes` → `sync_boxes` → `remesh`. After queueing vertex writes, `remesh` submits an empty command list and waits for that submission, up to sixty seconds. The wait includes earlier work on the shared queue. The frame's brick patch is still in its unsubmitted encoder at this point. Removing whole-world CPU packing will leave this GPU synchronization on the edit path.

**Why tests miss it:** Fresh-versus-patched mesh checks and the hosted edit test validate the resulting picture after waiting. They do not assert that submission returns before GPU completion. Tiny isolated scenes also conceal queue backlog.

**Smallest fix:** Split measurement and frame APIs: the frame remesh queues writes without waiting; the explicitly timed/tool path may submit and wait. Let the eventual frame submission order vertex writes before their raster/BLAS consumers. Use asynchronous timestamps if upload GPU time is needed.

### R1 — Medium: fallback RTX warm-up escapes shutdown ownership

**Locations:** `H/warm.rs:111–129,445–470,477–519`; `H/hosted.rs:970–988`.

**Failure scenario:** A core whose pipelines were not supplied by the background store asks `hardware_sun_for` to compile hardware pipelines. This branch spawns a thread and drops its join handle. Neither `warm::stop` nor the Hosted thread list owns it. Shutdown can clear caches while this worker remains inside the driver; it can subsequently repopulate the RTX cache. The code's own shutdown contract explicitly requires joining compilation before unload. If spawning fails, the previously inserted `building` entry also remains permanently claimed.

This is a concrete lifecycle gap; an unload crash is a risk, not reproduced evidence.

**Why tests miss it:** Core claim/release and warm completion tests cover managed builds. They do not hold this fallback RTX worker in flight while stopping, or inject failure of its thread spawn.

**Smallest fix:** Register fallback RTX workers in a process-owned, joinable warm-up task list, serialize admission with stop, and release/mark failed the claim on spawn failure. Join before clearing stores.

### R2 — Medium: a sparse dig still invalidates whole-world derived work

**Locations:** `H/free_cam.rs:365–382`; `G/render_core.rs:1074–1079,1864–1877`; `G/render_core/skycut.rs:184–225`; `S/rcore_skycut.wgsl:27–36`; `G/mesh_core/water.rs:529–544`.

**Failure scenario:** After the known packing fix, one dirty 8³ brick becomes a full-height x/z tile. Any nonempty patch invalidates the entire slicer sky cache and water surface layer. At a cut of 64 in a 512×128×512 world, the sky rebuild invokes the 17-ray fan for **16,777,216 cells**, including solid cells and cells whose sky is already fully open. The water builder also scans every brick under the cut. This defeats the plan's local sky-cone edit budget independently of the known packing cost and steady lake shading cost.

**Why tests miss it:** `core_tests/sky_cut.rs:60–125` checks exact colours and whether a rebuild occurs, not its work extent. Small scenes make whole-volume regeneration inexpensive.

**Smallest fix:** Preserve dirty-brick y extent for local mesh work; distinguish terrain changes from water/appearance changes; carry the terrain sky influence region to cache dispatches. Skip cells that provably need no fan, without excluding open cells used by life/water. Update water geometry by affected chunks plus boundary neighbours.

### R3 — Medium: upload splitting does not bound the mesh vertex pool

**Locations:** `G/mesh_core.rs:1191–1209,1272–1276`; `G/mesh_core/mesher.rs:412–440`; `crates/cubarium-gpu/src/wgpu_backend.rs:362–381`.

**Failure scenario:** A sufficiently fragmented 512² world fits the voxel dimensions and split upload ring but exceeds the device's single-buffer limit when meshed. `repack` puts all positions in one buffer, with 25% spare, without checking `max_buffer_size`. Eight checkerboard terrain layers in a 512×128×512 world, conservatively omitting floor underside faces, imply 6,160,384 unmergeable quads and a **370,409,472-byte position buffer**, exceeding the app's 256 MiB default. Individual chunks remain within their quad limit.

Growth also abandons old chunk slots until a whole-world repack; repeated digging or stamped geometry churn can therefore turn a local edit into full meshing and pool upload before any buffer limit is reached.

**Why tests miss it:** Small mesh fixtures and typical smooth generated-world measurements do not exercise global fragmentation or repeated slot growth. The upload split test addresses a different allocation.

**Smallest fix:** Preflight checked byte counts and fail/fallback cleanly before allocation. For the intended large-world edit path, page the vertex pool within device limits and reuse freed slots so local growth does not require a whole-world repack.

### R4 — Medium: the shade cap is neither a hard cost cap nor a sufficient class for future actors

**Locations:** `S/mesh_shade.wgsl:244–261,347–406`; `G/render_core/life.rs:704–740,765–805`; `G/mesh_core.rs:1244–1276`; tests `G/render_core/core_tests/lod.rs:266–329` and `core_tests/mesh_glyphs.rs:534–612`.

**Failure scenario:** At 512² far zoom, unmatched edge/material/sun classes still receive full shading after the nominal cap. A candidate borrow can itself trace a sun ray; if no matching sun class exists, the subsequent full shade repeats lighting. The plan's 7 ms extra-pass measurement is therefore not a worst-case budget. Plants retain their full pass, with LOD off, and actor passes still draw their geometry for each visible lap.

For animals/colonists added as stamped geometry, every stamped style/part currently shares one class plus the sun bit. Different coloured actors or emitters can borrow each other's colour once the cap engages; identical class is not proof of visual equivalence. Putting movement into chunk geometry also invokes remesh/BLAS churn instead of merely updating transforms.

**Why tests miss it:** Existing cap tests establish parity on chosen fixtures, not bounded shading work. The stamped-class test distinguishes stamped colour from terrain; it does not establish separation among several high-contrast stamped identities. Current small life tests do not represent the far-view population budget.

**Smallest fix:** Keep movable bodies in a separate instanced path with an explicit shadow/lighting contract. Before relying on the cap for 512², count actual shaded texels, class fallbacks and sun queries; reuse a computed sun result. Exclude heterogeneous stamped samples from borrowing or give them a colour/role-compatible class, then check both local contrast and aggregate parity.

## Tests that would catch these

These are proposed mechanism checks, not tests run by this review. Keep GPU fixtures tiny and bounded; no large-world GPU stress run is necessary to prove the allocation defects.

1. **D1:** Factor sample support selection into a pure check with 1×/4× available and 8× unavailable. Require Mesh{4} success and an explicit Mesh{8} failure. Supplement with a headless 4×-only adapter when available.
2. **D2:** Reuse one core through Mesh(A) → Ray(B) → Ray(A) → Mesh(A), changing the view before the last frame; compare all outputs to a fresh core. Repeat with water and life disabled through A→B→A, then enabled. Include pending readbacks.
3. **D3:** Use the 16×8×16 column fixture above in the **production** water layer. Compare emitted geometry with the existing CPU boundary oracle, require complete geometry or the explicit fallback, and require stored count/draw count consistency. Do not enlarge only the test buffer.
4. **D4/D5:** Count explicit blocking GPU polls through the actual Hosted path after warm-up, with a pointer present and then a class-changing edit. Async steady-state submit should issue none. Separately check that each delivered pick has the delivered image's camera/tag. This avoids unreliable timing thresholds.
5. **R1:** Hold a mock fallback compiler at a barrier, start shutdown, and verify shutdown joins it before clearing stores. Inject thread-start failure and verify the key is no longer `Building`.
6. **R2:** On a small two-region scene, patch one terrain brick and verify the cache's affected region against the per-pixel oracle. Assert water-only changes do not rebuild the terrain sky fan. Count dispatched cells rather than pinning milliseconds.
7. **R3:** Pure allocation-planning tests at the device cap, including the checkerboard-derived counts and arithmetic overflow. Exercise repeated grow/shrink of a few chunks and verify freed capacity is reused; do not allocate the giant fixture.
8. **R4:** Make far pixels contain multiple differently coloured stamped parts and partial-shadow values; compare cap on/off by region as well as whole-image statistics. Record full-shade and sun-query counts on an edge-dense fixture. Use a separately requested bounded 1080p study for the actual 512² life-plus-terrain budget.
