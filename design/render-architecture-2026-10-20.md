---
design_status: exploration
last_reviewed: 2026-10-20
decision_refs: []
---

# The colony game's renderer: architecture and slices (2026-10-20)

RENDER-ARCH picks the free camera's render architecture from the bake-offs merged on 2026-10-20 and
plans the work in slices. It is a recommendation and a plan. It decides nothing that is Wrysk's.

## Wrysk's calls this rests on

- **Q9 (2026-10-19, `design/colony-sim-roadmap-2026-10-19.md` §8).** A Timberborn-style free camera in
  our own wgpu renderer, drawn **smooth and antialiased**, with **today's voxel edge rules**. The low-res
  pixel look is out. The look is his: today's look carries over, and any new look choice is labelled a
  study choice.
- **D-0005 still holds.** Godot owns the app, and our Rust renderer draws the world. "Mesh raster" below
  means our own wgpu raster, not Godot's meshes.
- **RTX (2026-10-20).** "could we try using nvidia RTX accelleration?? thatd be super cool and exciting
  to try"; then "i approve" for the one `unsafe` line that switches on wgpu 30's experimental ray
  queries **for the headless trial** (`crates/cubarium-gpu/src/rtx_token.rs:16`). Shipping ray queries
  in the app goes past that approval (question 1 below).
- **Budget.** The whole free-camera frame takes at most 16 ms at 1080p at normal zoom on his RTX 5080.
  The GPU is shared with vLLM, Blender and agents' runs, so every number here carries ±20–60% noise.
  Roadmap §6 adds at least 30 fps while the camera moves, and an edit batch hitches at most ~100 ms.
- **4K target and the engine question (2026-10-23).** After the wgpu-port slowdown, asked whether to trial
  Godot's own renderer side by side: "idk actually ... i feel like theres more stuff we can focus on first. my goal
  would be to at least reach 60 fps at 4k, though really id expect this to run closer to 120 on my card.. that gives
  a 8ms budget or so." So: at least 60 fps at 3840×2160 on his RTX 5080, aiming for ~8 ms a frame; the engine
  trial is deferred, not refused.
- **VRAM target (2026-10-23).** After the colony view ran out of GPU memory above ~1080p on his 5080 (vLLM
  resident): "a game like this should say it requires 4gb at most probably. 6-8 maybe for 4k? tbh idk what industry
  guidelines are." So: the whole app within 4 GB at 1080p and 6–8 GB at 4K. The free camera at 4K measured ~7.25 GB
  (550 B a pixel). Cut per-pixel memory look-neutral first; thinner AA is his option. DLSS "would be hella interesting
  to try at some point".
- **Elsewhere.** Animals move into bevy ECS in other lanes. Colonists dig single 0.125 m voxels through
  TerrainLog, and the snapshot carries `PackSnapshot::dirty_bricks()`
  (`crates/cubarium/src/sink/gpu/snapshot.rs:218`).

## Evidence (merged on main; each package's report is its commit message)

| Package | Commit | What it showed (1080p, RTX 5080, wide world 640×128×96 unless noted) |
| --- | --- | --- |
| RENDER-CORE | 6b9fadc5 | Ray core: one DDA ray a pixel over 4³/16³ bricks, adaptive 3×3 AA. Core 4–7 ms at normal zoom, overview 7–10, whole strip ~22. |
| RC-SKY | 8710210c | Sky, weather, haze and bloom as post passes over the core's outputs: +0.13–0.5 ms. |
| RC-LIFE | f30199fd | Figures as cubes into 4× MSAA layers; plants as boxes at ss2. Plants 1.9–3.2 ms, figures 0.2–0.7. Frame 6–8 ms normal, 7–12 overview. |
| RC-WATER | 3cf45423 | Water as a volume walked over water bricks. It adds 4.3–13 ms (frames 9–23 ms). The water pass is 0.55–3.1 ms; **refineWater (the 3×3 AA of water pixels) is 3.9–12.4 ms.** |
| RC-FIX | 181c9c82 | The slicer's cut adds back the sky light that only cut terrain blocked: a 17-ray fan per shaded texel (`rcSkyCut`, `rcore.wgsl:438`). |
| MESH-BAKEOFF | ab0a431e | Greedy 16³ chunk meshes plus MSAA, shaded by the core's own functions. Same picture, 1.3–2.5× faster at normal and overview zoom. Raster takes 0.04–0.22 ms in every view; shading is the cost, and the sun march is 1.2–13.4 ms of it. A dig remeshes in 0.4 ms. |
| RTX-TRIAL | 1e795da2 | Brick-AABB acceleration structures **lose** to the march. Triangle visibility rays are about 3× faster than the march. |
| RTX-MESH | 367f9c5a | Per-chunk triangle BLASes from the mesh slots, a TLAS over 3 laps, and non-opaque stop geometry for partial light. **Same picture** (0 px differ in every view but e-far: 8–10 px, max 9/255). The sun at 8× is 2–4× cheaper. A dig's BLAS and TLAS update takes 0.23 ms GPU. Slicer views get slower (the fan plus ray-query occupancy). 512×128×512 loads only on a device given the adapter's buffer sizes. |
| RC-GODOT | 41056f5a | V draws through `render_core` from `Hosted`. Core plus resolve 5.96 ms GPU at normal zoom, but the presenter's wall time is 10.5 ms, including an 8 MB synchronous read-back. |

Run folders: `art/gen/runs/{mesh-bakeoff,rtx-trial,rtx-mesh,rc-water,rc-stream}-2026-10-20/`. The
numbers below come from `mesh-bakeoff…/study/mesh.txt`, `…/scale/mesh.txt`,
`rtx-mesh…/study-rerun/rtx-mesh.txt`, `rtx-mesh…/w512/rtx-mesh.txt` and `rc-water…/water.txt`.

**Wrysk's call on RTX in the app (2026-10-20):** asked whether the app's own device may turn on wgpu's experimental ray
queries (the same approved `rtx_token.rs` line; on only where supported, a setting to turn it off, automatic fallback to
the march), he answered "yes enable in app". RTX-APP goes ahead after MESH-GLYPHS.

## 1. The recommendation

**Visibility comes from our own mesh raster at 4× MSAA, everywhere and at every zoom. Shading reuses
the core's functions, and today's picture is kept. The sun is the same ray, traced in hardware on an RTX
device and marched everywhere else. Water surfaces join the raster. The slicer's sky fan is cached per
cell.**

### 1.1 Primary visibility

**Choice: the mesh raster** (`mesh_core.rs`, `mesher.rs`, `mesh_raster.wgsl`, `mesh_shade.wgsl`) as
`RenderCore`'s primary. It writes the same outputs (colour, centre, depth, surface, motion), so the
sky, life, picking and capture code attach unchanged.

- **Why.**
  - At the same picture, terrain takes 1.1–4.5 ms at 4× against the ray core's 4.1–7.4 ms at normal
    and overview zoom.
  - The raster itself is 0.04–0.22 ms even with 153k triangles at 512² far.
  - A dig remeshes in 0.4 ms CPU plus 0.2–0.3 ms of upload.
  - Its chunk slots are already the BLAS inputs that won the RTX trial.
  - Against the 3×3 reference, mesh 4× is mean 0.05–0.26/255 and p99 1–4. Mesh 8× is 0.04–0.21 and
    p99 1–3. The core's adaptive AA is mean 0.04–0.09 and p99 1. All of these are far below a visible
    difference.
- **4× rather than 8× (my call).** Both match the reference invisibly. 4× is 0.2–4.8 ms cheaper on the
  hardware arms and up to 14 ms on the march at 512² far (`rtx-mesh` rerun: e-far 3.85 against
  6.21 ms on the hardware path), and 8× stays one switch away.
- **Ruled out: a per-zoom mix of ray core and mesh.** Far zoom costs both paths the same way: texels
  smaller than a pixel all get shaded. A mix would mean two primaries kept at parity and a visible
  switch point, for no measured gain (e-far mesh 4× march 7.2 ms against the core's 11.9).
- **Ruled out: hardware primary rays.** Brick AABBs lost. Triangle visibility for one camera ray, one
  sun ray and four AO rays was 0.21–0.57 ms, and the raster does the camera ray alone in 0.04–0.22.
- **The ray core stays as the reference** (§2). It is the parity reference for tests and captures, and
  for one release it is also a fallback switch (`CoreLook.primary = Ray`).

### 1.2 Lighting

- **The sun keeps one ray per shaded texel, today's rule** (`rcSun`, `rcore.wgsl:251`: partial light
  through plants, logs and interim animals; figures through the figure sun map).
  - On an approved RTX device it is traced against the RTX-MESH BLASes, with the same picture.
  - Everywhere else it is marched over the bricks.
  - No shadow map. A shadow map can't carry the partial light and would change the look.
- **Sky light stays today's staged sky plane** (`skyOpen`, from `VoxelView::sky_visibility`, kept
  current by TerrainLog's sky memo).
- **The slicer's sky fan moves out of the frame (SKY-CUT).** `rcSkyCut(o)` depends only on the open
  cell `o`, the slicer level and the terrain. Its 17 rays are cast once per open cell, into a 3D R8
  texture at cell resolution, whenever the level or the terrain under the cut changes. `rcSky` reads
  it.
  - Which cells: every open cell under the cut whose staged plane is below 1. That is more than the
    cells beside a face, because `rcSky` is also read at figure cells (`rcore_figure.wgsl:140`) and at
    water surfaces (`rcore_water.wgsl:314`).
  - The result is exact: same picture.
  - b-slice drops from 38.6 ms (ray core, terrain alone) or 27–39 ms (mesh) to about the
    MESH-BAKEOFF figure from before the fan: mesh 4× 1.5 ms.
  - Each slicer step costs a one-off rebuild (estimated). It is 1–3 ms if only the ~250k cells beside
    a face are needed, and up to 10–20 ms if every qualifying open cell is (scaled from the
    per-pixel cost). Either way it is inside the 100 ms command-feedback budget, and SKY-CUT measures
    it.
  - It also removes the ray-query occupancy loss in sliced views. RTX-APP re-measures that.
- **AO stays today's crease lookup** (`rcCrease`, `rcore.wgsl:377`). Hardware AO would be a new
  look; it isn't proposed.
- **Water reflections stay marched** (0.21–0.49 ms; hardware saves at most ~0.35). Hardware
  reflections are a later option on the RTX device, not part of this plan.

### 1.3 Water

**Choice: water surfaces enter the raster (WATER-RASTER), and refineWater retires.**

1. A compute pass builds the water's surface quads on the GPU from the uploaded water fields, every
   time the water is uploaded. It covers wet cells' tops at their fill rows, sides open to air, and
   falling-water faces under today's flat rule. It skips dry 4³ bricks (brick bit 8) and writes an
   indirect draw.
2. The quads are rastered into their own MSAA visibility layer, depth-tested against the terrain.
3. Each distinct entry texel in a pixel is shaded once, as terrain texels are, with RC-WATER's own
   functions:
   - surface terms at the entry texel, as today;
   - the volume walk (Beer-Lambert, in-scatter, skin, cut face) starting at the rastered entry instead
     of at the camera;
   - the floor colour per sample from the dry shade;
   - the Fresnel mirror traced once a pixel.
4. Water edges get MSAA coverage instead of a 3×3 supersample.

- **Why.**
  - refineWater is 69–90% of water's cost (`rc-water…/water.txt`), and it is the part a raster
    removes.
  - Interior water pixels then cost one short walk from the entry; edge pixels cost two.
  - Estimate: water +1–5 ms, against today's +4.3–13 ms.
- **What it fixes on the way.** Three of RC-WATER's open defects:
  - the mirror reads RC-SKY's sky, not the placeholder;
  - bloom is attenuated through water;
  - life is drawn before water, so animals sit under the surface, not over it.
- **RC-STREAM.** Wrysk's pick from the softer-stream candidates is ported here. Candidate B, the
  smoothed surface, costs +6–14 ms as a field in the volume walk (`rc-stream…/dev/stream.txt`). On a
  surface mesh it becomes interpolated normals, so it shouldn't be ruled out on cost.
- **Ruled out.**
  - The volume walk with today's refineWater: over budget, with frames of 17.5–23.3 ms in water-heavy
    views.
  - The volume walk with fewer AA samples on water: about half the refine cost, still +2.5–7 ms, and
    a look trade-off he'd have to judge. The raster avoids the trade-off.

### 1.4 Life passes

The life passes are kept as they are (`render_core/life.rs`, `rcore_life/figure/plant.wgsl`). They
raster over the core's targets and depth-test against the core's depth, so any primary feeds them.

- **Order changes in WATER-RASTER:** life, then water, then sky.
- **Laps at ZOOM_MAX** (the LIFE-TESTS DEFECT: `MAX_LAPS` 8 from the first lap, `life.rs:32`) take
  the mesh raster's own per-lap frustum list. One law then serves both.
- **Far-zoom life is unmeasured.** It is RC-LOD's first measurement.

### 1.5 LOD for far zoom and 512² maps

Geometry needs no LOD (raster ≤ 0.22 ms). The far-zoom cost is the `extra` shade pass: texels smaller
than a pixel each get shaded.

| View | `extra` (4×, march) | Total |
| --- | --- | --- |
| e-far | 6.27 ms | 7.23 ms |
| 512×320 far | 11.2 ms | 12.9 ms |

**RC-LOD:**
- Where a face texel projects under about one pixel, cap the distinct texels shaded per pixel (the
  two with most coverage). The other samples take the colour of the nearest shaded texel on the same
  face.
- Bound: the capped picture stays within mean 0.5/255 and p99 4/255 of the uncapped one.
- If the cap can't meet that bound, the slice stops and asks.
- Plants drawn under about one pixel become one box each.
- The laps law from §1.4.

**As built (RC-LOD, merged 2026-10-20):** two texels broke the bound at 512² far (p99 5), so the
default caps at **three** texels where a texel is under 1 px, with a fourth taking the nearest
coloured texel of any face (`mesh_core::ShadeCap`; my call: the bound is the requirement, the count
was the means). Parity against uncapped: mean ≤ 0.12, p99 ≤ 2 in every view; nearer than
d-overview the cap never engages. `extra` drops 4.5 → 3.6 ms (e-far), 8.7 → 7.0 ms (512² far).
The plant one-box LOD ships **off**: at 512² far it gives p99 8. Exact `laps()` replaces `MAX_LAPS`
for mesh and life. Open: 512² far is ~19.5 ms without the interim water refine (plants 8.5 ms,
extra 7 ms); drawing whole plants as one box is a look call for Wrysk, later.

### 1.6 Edits

- **The flow.** TerrainLog commits a dig batch, and the snapshot names its dirty 8³ bricks. Then:
  1. the core's 4³/16³ bricks are patched (`update_tiles`, 0.05–0.1 ms);
  2. the 16³ chunks holding those bricks, and their neighbours across a touched border, are remeshed
     from the CPU-side cells;
  3. on RTX, those chunks' BLASes and the TLAS are rebuilt (0.23 ms GPU for a dig).

  It is a rebuild, not a refit: a dig changes the triangle count.
- **No GPU read-back on the edit path.** Today's `MeshCore::update_tiles` reads the volume back
  (`mesh_core.rs:279`; 6–13 ms for 8 tiles). RTX-MESH classifies stop cells over the whole world and
  reads them back (4.7–21 ms).
- **One CPU-side source.** The terrain mesh, the stamped glyph cells and the RTX stop geometry are all
  built from the CPU-side cells for the dirty chunks only.
- **The cost of a 0.125 m dig order** touching about 8 chunks, estimated:
  - 1.6 ms CPU plus upload;
  - 0.3 ms GPU for the acceleration structures;
  - when the slicer is cut, a local fan-cache update over the dig's sky cone (TerrainLog's
    `SkyCone`), est. ≤ 3 ms.

  That is far inside the ~100 ms edit hitch, and flat in map area.
- **Water** has no CPU meshing: its surfaces are rebuilt on the GPU from each water upload (§1.3).

### 1.7 Device limits

- **The wide world fits the portable defaults.** The free camera stays inside them: 4 storage images
  a stage and 256 MB buffers, the limits that already shaped the mesh path's separate motion pass.
- **512² (UPLOAD-SPLIT).** The walk's upload ring needs 418 MB in one buffer
  (`wgpu_backend/voxel.rs:944`, `upload.rs:30`). It gets split into buffers of 256 MB or less, so a
  512×128×512 world loads on the default device and on lesser GPUs.
  - The alternative, asking for the adapter's buffer limits, works only where the adapter has them.
  - The walk's pictures stay byte-identical.
- **The RTX device** adds `EXPERIMENTAL_RAY_QUERY`, acceleration-structure limits and `BLAS_INPUT` on
  the mesh pool, with +72 MiB (wide) or +356 MiB (512²) of VRAM.
  - Its hardware-sun pipelines take the driver about 70 s to compile cold, so they go into the
    background warm-up, and V draws with the march until they are ready. The picture is the same.

### 1.8 The GPU-to-Godot frame handoff

- **Today.** The presenter thread blocks twice per frame:
  - `free_frame` waits on the upload-only walk frame (`free_cam.rs:236`);
  - the resolve is read back synchronously (8 MB).

  Wall time is 10.5 ms against 5.96 ms GPU. Godot then copies the bytes into an `Image` and calls
  `ImageTexture.update` (`game/world/world_view.gd:443`).
- **Choice (APP-FRAME): an async read-back ring.**
  - It reuses `cubarium_gpu::target::readback::ReadbackRing`, which today's view already uses.
  - Frame N maps while frame N+1 draws, for one frame of latency.
  - The wait after the upload-only frame goes: queue order already orders it.
  - That removes the ~4.5 ms stall. The copy itself is about 0.2–0.5 ms of GPU (estimated).
  - Godot's upload stays on its main thread, where `upload_ms` already counts it. APP-FRAME reports
    the number.
- **Not now: zero-copy.** A Vulkan image shared with Godot's RenderingDevice needs new `unsafe`
  (wgpu-hal interop plus `texture_create_from_extension`), which means a fresh approval. It belongs to
  the VR track (roadmap SC4).

### 1.9 The non-RTX path

- **Where it runs.** The march path is everything above without the BLAS: the same code, shaders and
  picture, and the measured hardware-against-march difference is at most 10 px.
  - It runs on any wgpu device with compute and 4× MSAA: GPUs without ray queries, other backends, and
    the app whenever ray queries aren't approved or the adapter lacks them.
  - The panel and the cube keep today's walk. The free camera doesn't go there, and the walk stays
    byte-for-byte unchanged.
- **Its cost.** The march adds, against the hardware sun (4× arms, interleaved):
  - +0.4 ms at today's view;
  - +0.7 ms at three-quarter and close-up;
  - +1.4 ms at overview;
  - +4.5 ms at e-far;
  - +2.7 ms at 512² mid;
  - +6.4 ms at 512² far.

### 1.10 Frame budget per view (1080p, ms)

- **Today:** the ray core as merged, measured, with life and sky on unless noted.
- **Proposed:** sums of measured parts. *Estimates* are marked "est." and include WATER-RASTER's water
  (est. 1–5 ms, from the measured water-pass cost of 0.55–3.1 ms).

| View | Today (ray core) | Proposed, RTX | Proposed, march | Inside 16? |
| --- | --- | --- | --- | --- |
| Normal, dry (b three-quarter) | 6.8 | 4.5–6.9 | 5.2–8.1 | yes, both |
| Normal, water-heavy (c close-up, f lakeside) | 17.5–18.4 | 5.7–11 est. | 6.4–12.2 est. | yes, both |
| Overview (d, lake in view) | 10.2 dry / 23.3 water | 6.5–10 est. | 7.9–11.9 est. | yes, both |
| Far (e, the whole strip) | ≥ 22 (terrain alone 11.9–16.6) | 8.1–13.4 est. | 11.4–17.8 est. | RTX yes; march needs RC-LOD |
| Slicer (b-slice) | 38.6 (terrain alone) | 4–6.5 est. | 4.2–6.5 est. | yes, both; plus a one-off 1–20 ms rebuild a step |
| 512² mid (terrain only) | 5.6–8.4 | 2.8 + life/water | 4.3–5.5 + life/water | likely |
| 512² far (terrain only) | 18.3–25.5 | 8.3 + life/water | 12.9–14.7 + life/water | needs RC-LOD |

The parts behind the proposed columns:

| Part | Normal (b) | Overview (d) | Far (e) |
| --- | --- | --- | --- |
| Terrain, hardware sun | 1.75 | 2.62 | 3.85 |
| Terrain, march | 2.49–3.04 | 4.06–4.51 | 7.23–8.34 |
| Life (RC-LIFE) | 2.5–4.5 | 2.7–3.9 | est. 3–6 |
| Sky (RC-SKY) | 0.13–0.5 | 0.17–0.5 | ≤ 0.5 |
| Water (est.) | 0.1 dry, 1.5–4.5 wet | 1–3 | 1–3 |
| Slicer fan | ~0 per frame | | |
| Handoff | off the GPU critical path after APP-FRAME | | |

### 1.11 What each choice costs to build

| Choice | Slices | Size |
| --- | --- | --- |
| Mesh primary in the app (with stamped glyph cells and CPU-side remesh) | MESH-PRIMARY, MESH-GLYPHS | L |
| Slicer fan cache | SKY-CUT | S |
| Async handoff, dirty-brick wiring, camera collision | APP-FRAME | M |
| 512² on the default device | UPLOAD-SPLIT | S |
| Water in the raster | WATER-RASTER | L |
| Far-zoom LOD | RC-LOD | M |
| Hardware sun in the app (on his go) | RTX-APP | M |
| Retiring the losers | RETIRE | S |

### 1.12 What the recommendation rules out

- Two primaries kept at parity in the app.
- Hardware primary rays, and brick-AABB acceleration structures.
- Any new lighting term: ray-traced AO, shadow maps, a different sky light. Hardware only accelerates
  rays the picture already casts.
- Today's 3×3 supersample of water pixels.
- GPU read-backs on the frame and edit paths.
- Zero-copy handoff and temporal AA for now. TAA ghosts animals; `motion` stays its hook.
- Godot drawing the world (D-0005).
- A separate RTX device beside the app's. Both draws read one set of world inputs, so ray queries
  ship on the app's device or not at all.

## 2. What happens to the existing code

**Promoted to the app's path:**
- `wgpu_backend/mesh_core.rs`, `mesh_core/mesher.rs`, `shaders/mesh_raster.wgsl` and
  `mesh_shade.wgsl` become `RenderCore`'s primary. MeshCore's copy of the camera block folds into
  RenderCore's. `read_volume` leaves the edit path.
- `mesh_core/rtx.rs` and `shaders/mesh_rtx.wgsl` become the sun on an approved RTX device. Until then
  they stay the headless trial behind the off-by-default feature.

**Kept as they are:**
- `render_core/camera.rs`.
- The 4³/16³ bricks (`rcore_bricks.wgsl`; the march, the water walk, the mirror, the fan cache).
- The shading library in `rcore.wgsl`: `rcFrame`, `rcSolidFace`, `rcLit`, `rcSun`, `rcCrease`,
  `rcSky`, `rcGlyphFace`/`rcGlyphOpaque`, `rcSkyDir`.
- `render_core/sky.rs`, `rcore_sky.wgsl`, `rcore_bloom.wgsl`.
- `render_core/life.rs` and its shaders.
- RC-WATER's shading functions in `rcore_water.wgsl`.
- `read_surface_at`, used for picking.
- `CorePipelines` and its warm-up (mesh pipelines join it; hardware pipelines join it in RTX-APP).
- `free_cam.rs`, `hosted.rs`'s free API, the Godot free camera.
- `rtx_token.rs`, unchanged: still the one approved `unsafe`.

**Kept as the reference only.** `RenderCore`'s primary DDA, flag and refine (`Primary::Ray`,
`Antialias::Everywhere{3}`) stay the parity reference in tests and captures. The app doesn't draw with
them after the switch.

**Retired:**
- refineWater, in WATER-RASTER.
- The brick-AABB trial in RETIRE: `render_core/rtx.rs`, `shaders/rcore_rtx.wgsl`,
  `examples/rtx_trial.rs` and the `PassOverride` hook. Its findings stay in 1e795da2.
- The blocking upload wait and synchronous read-back in `free_frame`, in APP-FRAME.
- The whole-world stop-cell classify and read-back, in RTX-APP.

**Tests today:**
- `render_core/core_tests.rs` (15: camera, bricks, slicer, AA, surface, motion, shared inputs).
- `core_tests/water.rs` (7) and `core_tests/life.rs` (12), `sky_tests.rs` (9), `camera.rs` (7).
- `free_cam.rs` (8), `hosted_free_tests.rs` (15), and `game/tests/free_cam_test.gd` and
  `free_cam_shots.gd`.
- The mesh path has the mesher (6) plus shader validation; its tests were deferred until this
  architecture call. RTX has examples only.

**Test-author passes the slices need:**
- **MESH-TESTS** (after MESH-PRIMARY and MESH-GLYPHS):
  - the output laws (surface, depth, motion, alpha share) hold for both primaries;
  - the mesh matches the ray reference on non-edge pixels of small fixtures;
  - remesh after a dig equals a fresh mesh;
  - glyph cells and the slicer's cut tops;
  - the lap list covers every lap the rays meet.
- **SKY-CUT:** the existing slicer sky-light test, plus a dig under the cut.
- **FRAME-TESTS:** async ring order, size change, a dig visible on the next frame.
- **WATER-TESTS-2:**
  - the 7 water tests re-pointed, with their expectations unchanged;
  - the 3×3-refine test replaced by coverage AA at a water edge;
  - life under water;
  - the mirror's sky.
- **LOD-TESTS:** the cap's bound, and the ZOOM_MAX laps DEFECT un-ignored.
- **RTX-TESTS** (skipped where the adapter has no ray queries):
  - without the feature, the same picture;
  - BLAS after a dig equals a fresh build;
  - stop geometry passes the same partial light as the march.

## 3. Slices

The rules for every slice:
- **Setup.** Each slice works on its own worktree and branch off main, with the target seeded by
  `scripts/seed-target.sh`, and commits with explicit paths. The parent merges.
- **Running work.** No tool call runs over 5 minutes (`timeout 270`), and longer work goes through labd.
- **GPU safety.** New kernels run at ≤ 160×90 first, loops stay bounded, and work stops at the first
  sign of a hang.
- **Windows.** No windows; captures are headless.
- **`unsafe`.** None beyond `rtx_token.rs`.
- **The walk stays byte-identical.**

`renderer-worker` is Opus at high effort; "xhigh" means that agent with the `effort` parameter set to
xhigh. **V keeps working at every step.** Group 1 never changes V's default picture, and the switch to
the mesh path happens only in MESH-GLYPHS, once the mesh draws everything the ray core does.

### Group 1: start now, in parallel

| Slice | Agent | Files | Check |
| --- | --- | --- | --- |
| **MESH-PRIMARY** | renderer-worker (high) | `render_core.rs` (`CoreLook.primary`: `Ray` or `Mesh{samples}`; `record()` branch; MeshPipelines in `CorePipelines`), `mesh_core.rs` (writes into the core's targets), `mesh_shade.wgsl` (the water pass's wet flag), `sink/gpu/warm.rs` | Default stays `Ray`. Interim water on Mesh: the water pass walks its own centre ray to the raster depth; refineWater runs over the flag list as today. Parity of Mesh{4} against Ray at a–e and b-slice with stamped off: mean ≤ 0.5/255, p99 ≤ 4. Water, life and sky views match Ray within the same bound. `hosted_free_warm` V time doesn't regress. A times table for each view. |
| **SKY-CUT** | renderer-worker (high) | new `shaders/rcore_skycut.wgsl`, new `render_core/skycut.rs`; `rcore.wgsl` (`rcSky` reads the cache); one cam-layout entry each in `render_core.rs` and `mesh_core.rs` | Image against the per-pixel fan: 0 px differ at b-slice on both primaries. The slicer sky-light test passes unchanged. b-slice frame time, and rebuild time per step. **Merges before MESH-PRIMARY** (a two-line overlap in layouts). |
| **APP-FRAME** | renderer-worker (high; async) | `sink/gpu/hosted.rs` (`present_free`), `sink/gpu/free_cam.rs` (`free_frame`, `FreeRig` collision), one accessor in `render_core.rs` for the resolve texture, `game/world/world_view.gd` if the upload needs it | Async read-back ring with a synchronous fallback. No wait after the upload-only frame. `dirty_bricks` → TileBoxes → `update_tiles`. The camera eye stays above the terrain under it; the margin is a **study choice**. `hosted_free_tests`, `free_cam_test.gd` and `free_cam_shots.gd` pass. Presenter wall against GPU, and Godot `upload_ms`. |
| **UPLOAD-SPLIT** | opus-medium | `wgpu_backend/upload.rs`, `wgpu_backend/voxel.rs` (ring construction, chunked full uploads) | A 512×128×512 world loads on the default device. The walk's parity pictures change 0 px. `cargo nextest run -p cubarium-gpu` once. |

### Group 2: after MESH-PRIMARY merges

| Slice | Agent | Files | Check |
| --- | --- | --- | --- |
| **MESH-GLYPHS** | renderer-worker (high) | `mesher.rs`, `mesh_raster.wgsl` (per-sample alpha via `rcGlyphOpaque`), `mesh_core.rs` (remesh from the CPU-side cells; dirty 8³ bricks → chunks; per-chunk glyph and stop-cell lists) | Logs, wet plant cells, sprouts and interim animal cells drawn: Mesh{4} with stamped on against Ray, within the MESH-PRIMARY bound. Remesh equals a fresh build. Dig time, with no read-back. **Switches the app default to Mesh{4}**, with `Ray` one switch away. |
| **WATER-RASTER** | renderer-worker (**xhigh**) | new `shaders/mesh_water.wgsl` (GPU surface builder plus raster), `mesh_core.rs` (water layer in record and targets), `render_core.rs` (water section; order: life, water, sky), `rcore_water.wgsl`, `rcore_water_pass.wgsl` (entry from the raster), `core_tests/water.rs` | Against `Everywhere{3}` with water at c, d, f, g and h: mean ≤ 1/255, p99 ≤ 6/255, or stop and ask. Water time per view. The mirror's sky, bloom through water, and life under water. RC-STREAM's pick. refineWater deleted. |
| **RC-LOD** | renderer-worker (high) | `mesh_shade.wgsl` (`extra` cap), `mesh_core.rs` (cap parameters), `render_core/life.rs` (laps from the mesh's lap list; plant box LOD), `rcore_plant.wgsl` | First, measure e-far and 512² far with life and water on (needs UPLOAD-SPLIT). The cap stays within mean 0.5/255 and p99 4/255 of uncapped. The ZOOM_MAX laps DEFECT passes. The march path's far frame lands at 16 ms or less. |
| **RTX-APP** (only on Wrysk's go) | renderer-worker (high) | `wgpu_backend.rs` (the app's device takes the token when allowed and supported), `mesh_core/rtx.rs` (stop BLASes from MESH-GLYPHS's lists; no whole-world classify), `mesh_rtx.wgsl`, `sink/gpu/warm.rs` (hardware pipelines; V on the march until ready), the Cargo feature renamed `rtx` and on in the app and extension builds, an app setting | After MESH-GLYPHS. Same picture as the march (≤ 10 px). b-slice no slower than the march after SKY-CUT. Stop-geometry churn per sim tick on a running world. Cold V. Falls back to the march on an adapter without ray queries. |

Merge order inside group 2: MESH-GLYPHS, then RC-LOD, then RTX-APP, then WATER-RASTER. Each adds
small hooks in different functions of `mesh_core.rs`, and the largest slice merges main in last.

### Group 3

- **RETIRE** (opus-medium): the brick-AABB trial, and the `PassOverride` hook.
  - Check: `cargo check --workspace --all-targets`, with and without `--features cubarium/rtx-trial`
    (or `rtx` after RTX-APP).
- **Test-author passes** (`test-author`, §2) trail each merge.

### Timing

Window: Wrysk's Claude window runs to 2026-10-22.
- **Group 1:** four workers on 2026-10-20 and 21.
- **Group 2:** three or four workers on 2026-10-21.
- **Group 3:** 2026-10-21 and 22.
- **Critical path:** MESH-PRIMARY → MESH-GLYPHS → WATER-RASTER → RETIRE, about 18–24 worker-hours.

## 4. Engineering calls (mine), stated

- The mesh raster is the primary everywhere, with no per-zoom mix.
- MSAA 4× is the default; 8× is a switch.
- The ray core is kept as the test reference.
- The slicer fan is cached per cell, and the result is exact.
- Water surfaces go into the raster, and refineWater retires.
- AO stays the lookup, and reflections stay marched.
- The far-zoom shading cap stays under a parity bound, or the slice asks.
- The upload ring is split instead of raising buffer limits.
- The handoff is an async read-back ring; zero-copy waits for the VR track.
- Edits never read back from the GPU.
- Study choices for Wrysk to see when he flies it: the camera-collision margin (APP-FRAME). If a look
  difference shows up in captures, MESH-PRIMARY or WATER-RASTER stops and asks.

## 5. Questions for Wrysk

1. **Ray tracing in the app.** May the app's own GPU device switch on wgpu's experimental ray queries,
   so the sun is hardware-traced in the free camera? That needs the same one `unsafe` line already
   approved for the headless trial (`rtx_token.rs:16`, `unsafe { wgpu::ExperimentalFeatures::enabled()
   }`).
   - **What would change:**
     - the line is compiled into the app and extension builds;
     - the app's device reaches it, asking for `EXPERIMENTAL_RAY_QUERY` alone and only when the GPU
       supports it;
     - an app setting turns it off.
   - **The risk he'd be approving.** wgpu's own docs warn that its experimental APIs may hold
     memory-safety (UB) bugs that safe code can hit. The worst case is a crash or a lost GPU device
     mid-session, on a GPU his desktop shares. The picture is the same either way (≤ 10 px differ).
   - **Without it,** the march draws the same picture for +0.4–1.4 ms a frame at normal and overview
     zoom, +4.5 at the whole strip and +6.4 at 512² far. That is inside 16 ms on the wide world once
     RC-LOD lands, so nothing in the plan waits on the answer.
   - **My recommendation:** yes. On by default where supported, a setting to turn it off, and the
     march as the automatic fallback.

No look trade-off is forced by the architecture. The AA on water edges becomes MSAA coverage, held to
the parity bounds in §3. If a slice can't meet its bound, it stops and brings the trade-off to him then.
