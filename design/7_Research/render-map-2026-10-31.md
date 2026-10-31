---
design_status: exploration
last_reviewed: 2026-10-31
---

# RENDER-MAP: the live game's render path, and why it shows ~0.5–2 world pictures a second

Read-only analysis of main 1747f43e, 2026-10-31. Paths are relative to `/home/wrysk/wryskware/cubarium`.
Profiles: `render-profile-1031/whole.data` (10 s, all threads, self time), `hosted.data` and `session.data`
(6 s, one thread each). World: `saves/World 5 (autosave)/meta.json` = 512 × 256 × 512 cells, voxel 0.125 m,
143,520 plants (109,295 springturf), 1,095 animals.

Sizes used below (512 × 256 × 512):

| Thing | Count | Bytes |
|---|---|---|
| Cells N | 67,108,864 | — |
| Feed chunks, 16³ (`feed.rs:36-40`) | 32 × 16 × 32 = 16,384 | 12,288 each; 201 MB all |
| Volume texels, 4 B each (pack `master`) | N | 268 MB |
| Bricks, 8³ (`cubarium-gpu/src/voxel.rs:1823`) | 64 × 32 × 64 = 131,072 | 2 KB each |
| Free water f64 grid (world, and again in the pack's `Mirror`) | N | 537 MB each |
| Feed tracker planes (material, free, pore; `feed.rs:383-385`) | 3 × N | 201 MB |

Thread ids in `whole.data`: pack thread = tid 1569091 (26.1 % of all samples), session = 1569069 (23.1 %),
presenter = 1569089 (1.6 %), Godot main = 1568949 (0.6 %), water-0..11 ≈ 2.5–3.1 % each, TaskPool 0..11
≈ 0.6–1.5 % each. Note: `top` and the flat profile show "cubarium-hosted" for both the pack and the
presenter (thread names cut at 15 chars); the 84 % thread is the **pack**, the presenter is nearly idle.

---

## 1. Threads and loops

| Thread (name) | What it does each loop | Paced by | Waits on |
|---|---|---|---|
| **Session loop** `cubarium-session` (`session.rs:1679-1850`) | One clock period: drain commands (≤ 50 ms, `:1723-1737`), step the owed ticks (`:1780-1821`), **feed** (`:1874-1896`), **loop hook** = the renderer's snapshot copy (`:1853-1863`), publication (`:1898`), status. | `PERIOD` = 50 ms (`TICK_HZ` 20, `cubarium-voxel/src/lib.rs:148`; `session.rs:1559`). At speed 1 the pacer owes 1 tick a period (`console.rs:527-541`). When the period's work exceeds 50 ms the loop runs back to back and re-bases once over 1 s behind (`session.rs:1756-1761`). | The water pool and TaskPool inside `sim.step()` (fork/join). `rx.recv_timeout` when ahead (`:1695-1700`). The pack lane's mutex for a moment (`hosted.rs:278-293`). |
| **Water pool** `water-0..11` | Water phases of one tick (`World::restore_water_from`, fall, exchange). | The session's tick. | Joined by the session thread. |
| **Bio pool** `TaskPool (0..11)` (bevy, `cubarium-voxel-flora/src/step.rs:543`) | Flora (and other) parallel steps of one tick. | The session's tick. | Joined by the session thread. |
| **Hub ingest** (`session.rs:2255-2336`) | Receives `ToReader::Feed` and stores each dirty chunk into `hub.chunks` (a map, newest wins), the frame, events, publications. | The feed channel. | `shared.hub` mutex. |
| **Pack** `cubarium-hosted-pack` (`hosted.rs:1972-1989`) | Takes the posted `PackSnapshot`, **locks the sink** (`hosted.rs:1195`), applies the snapshot to the mirror, packs (`Packer::prepare_with`, `fill_with`), writes the upload into a staging buffer, publishes the pick map, **unlocks** (`:1227`), moves the frame clock to the snapshot's tick (`:1215-1226`). | Snapshots posted by the session (at most one waiting: `PackLane::claim` refuses while one waits, `hosted.rs:278-281`), and its own pack time. Condvar wait in 10 ms slices (`:298-318`). | **The sink mutex**, the lane mutex. |
| **Presenter** `cubarium-hosted-presenter` (`hosted.rs:1937-1968`) | `present()`: **locks the sink** (`:1269`) for the whole pass. On the app's path (every world drawn through the render core, APP-LOCKED-ORTHO, `:1313-1356`): `free_deliver` (finished frames out of the read-back ring), then `present_free` (`:1647-1814`): ease the camera rig, and when the key (camera, size, look, world version, particles, fine, figures; `:1739`) changed, `free_submit` (`free_cam.rs:971-1120`). Posts finished frames to the `Mailbox` after unlocking. | 60 fps cap (`game/world/world_view.gd:78` → `HostedOptions.fps`, `hosted.rs:1938`); `park_timeout`, 0.5 ms polls while frames are in flight (`:1965-1966`). | **The sink mutex** (held by the pack during every pack). GPU work is polled, never waited (`ReadbackRing` poll). |
| **Mesher workers** (short-lived, also named `cubarium-hosted`) | `Solid::reload(None)` classifies the whole volume, a z slab a thread (`mesh_core/mesher.rs:140-170`); `MeshCore::mesh` meshes ≥ 8 changed chunks over up to 16 threads (`mesh_core.rs:1605-1612`). Spawned by the presenter inside `free_submit`. | Each world upload the presenter takes. | Joined by the presenter (`std::thread::scope`), under the sink lock. |
| **Godot main** `godot` | Each Godot frame (vsync 120): `_take_frame` → `renderer.take_frame()` = `Mailbox::take`, non-blocking (`world_view.gd:1086-1091`, `hosted.rs:2160`); the GPU handoff copies the shared image into Godot's texture (`renderer.rs:916-960`). | Vsync. "Project FPS: 120" counts these, not world pictures. | Nothing of ours: `take` swaps under a short mutex (`hosted.rs:226-238`). |

Frame handoff: the presenter posts a frame only after the GPU finished it (`free_deliver` polls,
`hosted.rs:1529-1538`), and Godot imports it through a shared `VkImage` (memory fd). With
`godot_semaphore_fd_enabled: false` there are no GPU-side semaphores, but nothing waits on the CPU
either: the frame is already finished when posted. The handoff is not where time goes (Godot main 0.6 %
of samples).

**What paces a new world picture:** session tick rate (≤ 20/s, less at 512²) → snapshot posted only when
the lane is free → pack (whole duration under the sink lock) → presenter gets the lock → upload, remesh,
record → GPU → poll → mailbox → Godot. The slowest link is the pack, and the presenter is serialised
behind it.

---

## 2. Data path: a sim write to a pixel

Per update, in order. "Per pack" = per snapshot packed. Costs are shares of the profiles; absolute times
are estimates (see the end of this section).

1. **Sim write** (session thread + water/bio pools). The world's arrays (`material`, `free` f64, soil
   buckets), flora `stands`/`ground`/`cover`, fauna `animals`.
2. **Feed** (session thread, every period the world moved; `session.rs:1874-1896`):
   - `Tracker::update` (`feed.rs:556-638`): terrain from the edit record; free water: every cell of the wet
     set now and before, `water_byte` compared to the last byte; pore water: **N/4 = 16.8 M cells compared
     per update** (`pore_sweep` 4, `feed.rs:58`, loop `:619-637`). 33 % of the session thread on its own.
   - `update_surfaces` (`feed.rs:445-485`): every ground record's marks and every film mark rebuilt, compared
     per chunk; `update_vines` (`:492-523`): the whole `Cover::draw()`, a hash set of all faces, `face_cell`
     for every face, a sort per chunk.
   - `take_dirty` (`:651-660`): each dirty chunk copied out, 12 KB + its marks and vines.
   - `Frame::of` (`:204-320`): every animal, every plant (143,520) and every carcass into new vectors.
   - Sent as `ToReader::Feed`; the hub stores the chunks (`session.rs:2296-2301`).
   - **Nobody reads it in the live game.** `take_view` is called only by `game/world/legacy/world_view.gd:297`,
     `game/ui/dev/world_view_stub.gd:156` and two tools; the real view (`game/world/world_view.gd`) only
     calls `renderer.take_frame()`. The Godot extension leaves `SessionOptions.feed` at its default `true`
     (`crates/cubarium-godot/src/lib.rs:118-121`, default `session.rs:92`).
   - Feed symbols ≈ 55–61 % of `session.data` samples (Tracker::update 33.3, FloraView::ground_at 5.1,
     Ground::seed_mark 5.0, update_surfaces 3.7, vine face_cell 3.6, Frame::of 2.6, FaceDraw sorts 2.5,
     vine exits 1.6, Cover::vine 1.1, check_free 1.1, …). At 71 % CPU that is ≈ 0.4 core-seconds a second.
3. **Snapshot copy** (session thread, `LiveHook::period`, `hosted.rs:2807-2812` → `SnapshotCopier::fill`,
   `snapshot.rs:321-480`): config; material shared by `Arc` (edits copied by the edit record); wet set
   indices + values; pore window ranges; soil buckets every 4th fill; **every stand, every ground record,
   the cover, crowns, burrs, every animal, clutches, larvae** (`snapshot.rs:455-480`). `clone_from_slice`
   of `Ground` is 2.1 % of the session thread. Only when the lane is free (`hosted.rs:2753-2768`).
4. **Pack** (pack thread, sink lock held throughout; `hosted.rs:1194-1239` → `voxel.rs:927-930`,
   `:1710-1721`, `Stager::stage` `:1771-1872`):
   - `Mirror::apply` (`snapshot.rs:591`): wet values into the mirror's dense 537 MB f64 grid.
   - `Packer::prepare_with` (`voxel.rs:2545-…`): `Effects::observe`; stands rebuild — a loop over **all
     143,520 stands** computing each one's drawn signature (`stand_delta.rs:476-500`; `model_inputs`,
     `drawn_site`, `pick_sized`, `foliage_fractions`, `ripeness`, `wilt_level`, libm `pow`/`exp`/`round`);
     animals rebuild + carcasses; `PlantTracker::detect` (`plants.rs:295-…`) — if any dirty stand cell is a
     plant cell (`:322-326`), **gather every plant cell** again (`:327-336`); figure specs; vine key over
     every face draw; canopy update and recount (`voxel.rs` canopy block, `Canopy::update/stand_discs/
     plant_byte` ≈ 8 %); glow.
   - `renderer.stage` → `fill_with`/`fill_delta` (`voxel.rs:3364`, `:3716-3830`): compose each changed cell
     into `master` (268 MB, texture order) and mark its 8³ brick: terrain-patch cells, **every wet cell now
     and before**, the pore window (`pore_run` over porous runs in N/16 = 4.2 M cells, `PORE_SWEEP` 16,
     `snapshot.rs` / `voxel/mod.rs:382`), stand dirty cells ±x, plant cells of every moved canopy column.
     `Packer::overlay` 6.5 % (crown continuity per cell).
   - `write_upload` (`cubarium-gpu/src/voxel.rs:2044-2083`): owed bricks copied into a staging buffer, 2 KB
     each; **the whole 268 MB volume** when owed bricks > ¼ of all (32,768) (`:2053-2061`).
   - Column tops, weather, pick map (`PickMap::solid_bits_of` over N when the terrain version moved,
     `hosted.rs:1207-1213`).
   - Hot on the pack thread (`hosted.data`): PlantTracker::detect 11.3, fill_with 7.7, overlay 6.5, pow 4.5,
     round 4.4, exp 3.8, stand delta rebuild 3.4, VoxelView::pore 3.3, Canopy::plant_byte 3.1, Ground::seed_mark
     3.1, prepare_with 2.9, PlantTracker::build 2.9, foliage_fractions 2.9, Canopy::stand_discs 2.7, Canopy::update
     2.3, faded_key 2.2, model_inputs 2.1, drawn_site 1.9 (%). All of it is "per pack, over everything".
5. **Presenter upload** (presenter, sink lock held; `free_submit`, `free_cam.rs:971-1120`): when the world
   version changed, an upload-only frame copies the staging buffer into the GPU volume (`:1012-1037`);
   `record_tiles_with` patches the brick hierarchy under the dirty tiles — or **rebuilds all of it and marks
   every mesh and all water surfaces stale** when the tiles make more than `MAX_REGIONS` = 64 regions
   (`render_core.rs:650`, `:1445`, `:2823-2840`); tiles are runs of adjacent dirty brick columns along x
   within one 8-cell z row, full height (`free_cam.rs:915-935`), so any change scattered over more than 64
   runs takes the whole path. `mesh_frame_inputs` (`voxel.rs:4355-4376`, called `free_cam.rs:1109`):
   `Solid::reload` re-classes the dirty boxes from `master`, or **all 67 M cells on 16 threads** when stale
   All (`mesher.rs:150-170`), then meshes changed chunks on up to 16 threads (`mesh_core.rs:1605-1612`);
   the RTX TLAS slots of changed chunks (TLAS-DIRTY). Then the core passes are recorded and submitted.
6. **GPU** draws (section 3), copies into the read-back ring / shared image.
7. **Hand-over**: `free_deliver` polls (`hosted.rs:1529-1538`), copies rows into a CPU buffer, posts to the
   mailbox; Godot copies the shared image into its texture on its GPU.

**Rates, estimated.** The presenter spawns its mesher threads in bursts, one burst per world upload it takes.
`whole.data` holds 279 short-lived `cubarium-hosted` threads in 8.6 s, in **14 bursts** (at +0.0, 0.50, 0.62,
0.82, 2.27, 2.72, 4.05, 4.35, 5.45, 5.58, 5.77, 8.06, 8.23, 8.60 s), sizes 10–33 threads (≈ 32 = whole
reclassify + mesh, ≈ 10–16 = mesh only). That is **≈ 1.6 world uploads a second with gaps of up to 2.3 s**:
the "0.5 fps" Wrysk sees. With the pack thread busy 84 % of the time, one pack then takes on the order of
**0.5 s** (0.84 s of CPU a second ÷ 1.6 packs). Unsure: a burst could be skipped by perf if its threads were
never sampled, and a pack without ≥ 8 changed chunks spawns none. `pack_ms / packs` in `HostedStats` would
settle it (section 8).

---

## 3. What the GPU draws, and the CPU work that only feeds it

The app's look is `CoreLook::app()` (`render_core.rs:236-239`): **`primary: MESH_4X`** (chunk meshes rastered
with 4× MSAA) and **`sun: SunPath::Hardware`** (RTX ray-traced sun over a TLAS of chunk meshes);
`free_cam::app_look` adds the sheet stream (`free_cam.rs:38-40`). Passes (`render_core.rs:1-29`; per-pass
timers in `HostedStats.passes`, names `hosted.rs:732`):

1. **primary** — raster of the chunk meshes (or the ray DDA over 16³/4³ bricks when `Primary::Ray`), shade
   of the main texel; sun via the hardware TLAS.
2. **flag / refine** — adaptive 3×3 supersample of high-contrast pixels (ray primary).
3. **life** — plants and animals rastered over the colour (plant pass, figures; fine rigged animals).
4. **water** — rastered water surfaces (WATER-RASTER, `mesh_core::water`), screen-space water look.
5. **sky / weather / bloom / particles**, then **resolve** to sRGB.

CPU work that exists only to feed it: the whole pack (texels, styles, palette, canopy plane, glow volume,
plant slots, figure specs) on the pack thread; the brick-hierarchy patch decision, `Solid::reload` and
`mesh_chunk` (CPU meshing of the volume) and TLAS slot updates on the presenter; and, for nobody, the
session feed. The GPU itself ran at 13–21 % on the RTX 5080: **the GPU is not the limit.**

---

## 4. Camera path (world unchanged)

Input → `Hosted::free_orbit/free_zoom/free_pan_*` set `controls` under a short mutex (`hosted.rs:2278-2314`)
→ presenter's next pass (≤ 16.7 ms later) → `present()` **must first take the sink mutex** (`hosted.rs:1269`)
→ `present_free` eases the rig, sees a new key (`:1739-1743`), `free_submit` with no upload (version
unchanged) records and submits the core passes → GPU (a few ms) → poll → mailbox → Godot.

Nothing in that path reads world packing or the session thread **except the mutex**. But the world changes
every tick, so the pack thread is almost always packing the next snapshot, and it holds the same mutex
for the entire pack (`hosted.rs:1195` to `:1227`, ≈ 0.5 s estimated). The presenter can only take the
lock in the gaps between packs, and then usually has an upload + remesh to do first (the version moved).
A `std::sync::Mutex` is not fair: the pack thread releases and re-takes the lock within microseconds when
the next snapshot already waits (`pack_main`, `:1977-1987`), so the presenter can miss whole packs.

So **the camera is not smooth for the same reason world pictures are rare**: the presenter's 60 fps loop
is serialised behind the pack. Evidence: presenter 1.6 % of samples vs pack 26.1 %; GPU 13–21 %; Godot
120 fps. Confidence: high that the lock is held across the pack (code); medium-high that it dominates
camera stutter (a presenter lock-wait timer would make it certain, section 8).

---

## 5. Change detection: diff after the fact or marked at write time

| Change | How the render path finds it | What the sim already records at write time |
|---|---|---|
| **Terrain** | Marked at write time: the edit record, `terrain_changes_since` (`cubarium-voxel/src/world.rs:247`), used by the feed (`feed.rs:563-593`), the copier (`snapshot.rs:334-372`) and the pack's patch (DIG-PATH, `voxel.rs:2580-2587`). Whole-grid fallbacks remain: feed compare (`feed.rs:581-589`), `PickMap::solid_bits_of` over N per terrain version (`hosted.rs:1207-1213`). | `edit_log` (used). |
| **Free water** | Diffed after the fact: every update re-reads **every wet cell now and every cell wet last time** and compares bytes — feed (`feed.rs:594-614`), pack (`voxel.rs:3736-3774`). Cost ∝ wet cells, not changed cells. | The wet set (membership, `world.rs:331`), and **sleeping columns**: the water rules know exactly which columns did not move this tick (`cubarium-rules/src/water/sleep.rs`, "skipped … until something moves it"). Not used by the render path. |
| **Pore water** | Blind sweep: feed compares N/4 cells per update (`feed.rs:615-637`); pack compares N/16 per snapshot (`voxel.rs:3778-3803`). | Soil buckets per run (`cubarium_voxel::soil`), copied whole every 4th fill (`snapshot.rs`, `SOIL_EVERY`). No change list. |
| **Plants** | Diffed: each pack recomputes every stand's drawn signature (`stand_delta.rs:1-20`, loop `:476-…`) to find the few that moved; any moved plant cell re-gathers **every plant cell** (`plants.rs:315-336`); canopy recounts moved columns; feed rebuilds every ground mark each update (`feed.rs:445-483`). | Groundcover's dirty log, `changes_since` (`cubarium-voxel-flora/src/groundcover.rs:1004`) — used by the copier's tufts only. Stands carry no "drawn state changed" mark. |
| **Vines** | Diffed: the feed rebuilds and sorts every face each update (`feed.rs:492-523`); the pack hashes every face draw into `vine_key` each pack (`voxel.rs`, `:2680-2697`). | None. |
| **Animals** | Rebuilt whole each pack (`animal.rs:1416` `rebuild_without_living`, figure specs) and copied whole each period (snapshot, `Frame::of`). | None (positions change every tick, so a list is the right shape; the cost is small at 1,095). |
| **Light** | Sky plane on a worker per terrain version; canopy plane updated per pack (`Canopy::update`) and diffed (`l.canopy_plane != before`). | None. |

Why "after the fact": the renderer was built to draw any view of a world (a save, a snapshot, a candidate)
from its state alone; the sim's state is plain arrays with no change log except terrain and groundcover.
Wrysk's dirty-bit question is right: the water rules, flora and fauna each know at write time what they
changed (water even knows which columns slept), and the render path re-derives it by comparing.

---

## 6. Rain

Numbers are estimates from the code and sizes; the profiles were not labelled rain or dry.

- **Sim:** rain writes free water into exposed columns, which wakes sleeping columns (`sleep.rs`, "rain or
  delivered rain … wakes it"), so the water phases run on most of the 512² = 262,144 columns instead of
  the few that move: the tick gets slower and the wet set grows to ≥ one cell per exposed column (≥ 262 k,
  plus puddles).
- **Feed (unread):** checks ~2 × wet cells; nearly every surface chunk changes bytes → ~1,000–2,000 dirty
  chunks of the 32 × 32 chunk columns, × 12 KB = **12–25 MB copied per update**, plus marks and vines, sent
  to a hub nobody takes from.
- **Snapshot:** the wet set + values, 16 B per wet cell ≈ 4+ MB per fill.
- **Pack:** `fill_delta` composes every wet cell now and before; changed water bytes mark ≈ 64 × 64 brick
  columns × 1–3 bricks = **4 k–12 k bricks** → 8–25 MB upload per pack. If the presenter took no frame
  between packs, owed bricks accumulate (`BrickOwed::taken` clears only on a frame, `cubarium-gpu/src/voxel.rs:1908-1928`)
  and past 32,768 the pack writes **the whole 268 MB volume** (`cubarium-gpu/src/voxel.rs:2053-2061`).
- **Presenter:** rain makes changed brick columns in all 64 z rows, split by every dry gap → almost surely
  > 64 tiles → **the whole path**: rebuild all bricks, `MeshStale::All` → re-class all 67 M cells
  (268 MB read, 16 threads) and remesh changed chunks, and `water_layer.mark_stale()` → all water surfaces
  rebuilt (`render_core.rs:2835-2839`). All of it under the sink lock, so the camera stops too.
- **GPU:** rain particles and weather passes; still far under the GPU's budget.

So rain multiplies every "∝ wet cells" stage and tips the presenter into its whole-world fallbacks. Measure
`out.tiles` (`None` = whole) and `out.remesh` in `FreeSubmit` to confirm (section 8).

---

## 7. Root causes, ranked

1. **Design: one lock serialises world packing and camera frames.** `pack_snapshot` holds the sink mutex for
   the whole CPU pack (`hosted.rs:1195-1227`); `present()` needs the same mutex for every frame
   (`:1269`). Pack ≈ 0.5 s (estimate) → the presenter, and so the camera, gets turns between packs only.
   Evidence: presenter 1.6 % vs pack 26.1 % of samples, GPU 13–21 %, Godot 120 fps. Sound design: pack
   into CPU-side buffers the presenter never touches, and take a lock only to hand over a finished
   upload (a pointer swap); camera frames then never wait on the world. **Confidence: high** (code) that
   it blocks; **medium-high** that it is the main camera cause.
2. **Design: the renderer re-derives the picture from the whole sim state on one CPU thread every pack.**
   Every stand's signature (143,520), every plant cell on any plant change, every ground record, every
   wet cell, a 4.2 M-cell pore window, the canopy, every vine face; all on the pack thread. ≈ 1.6 packs a
   second (thread-burst estimate) — the world picture rate. Sound design: the sim marks what it changed
   at write time (stand drawn-state changed, water columns awake, soil runs moved) and the pack consumes
   those lists; the pack's independent parts run in parallel. **Confidence: medium** (rate inferred, not
   measured).
3. **Design: whole-world fallbacks on the presenter.** More than 64 x-run tiles (`render_core.rs:650`,
   `:2823-2840`) or more than ¼ of bricks (`cubarium-gpu/src/voxel.rs:2053`) turns a scattered change into a
   whole brick rebuild, a 67 M-cell reclass + remesh, a whole water-surface rebuild, or a 268 MB upload —
   under the lock. Tiles merge only along x in one z row, so scattered changes (pore window, rain, plants
   across the map) exceed 64 easily. Bursts of ≈ 32 mesher threads in `whole.data` suggest the whole
   reclass fires. Sound design: a dirty-brick bitmap with no region cap, or a cap far above 64 with
   per-chunk mesh work. **Confidence: medium-low** until `out.tiles` is logged.
4. **Waste: the session builds a feed the live game never reads.** ≈ 55–61 % of the session thread
   (≈ 0.4 core-s/s) on `Tracker`, surfaces, vines and `Frame::of` (section 2.2), every period, delaying
   every tick and the snapshot. **Confidence: high** that it is unread (grep); **medium** on the share.
   Turning it off is one option (`SessionOptions.feed`), a decision for the owner.
5. **Design: the sim at 512² is slower than its own clock.** Quiet ticks 58–75 ms vs a 50 ms period
   (`.claude/ledgers/colony-sim.md:59`), plus the feed and snapshot on the same thread → < 20 ticks/s, so
   motion also steps at tick granularity. Frame-clock interpolation moves only when a pack lands
   (`hosted.rs:1215-1226`), so animals jump by however many ticks a pack covered. **Confidence: medium**;
   `Status.step_ms`/`feed_ms` and Δtick per second would settle it.
6. **Local hot spots** (each fixable alone, none the design flaw): `PlantTracker::detect` gather 11 %,
   libm `pow`/`exp`/`round` ≈ 13 % of the pack (caller unresolved — dwarf unwinding failed), `fill_with`
   7.7 %, `overlay` 6.5 %, Canopy ≈ 8 %, `Tracker::update`'s N/4 pore compare (33 % of session).
   Memory: RSS 9.5 GB is consistent with several whole-grid copies (two 537 MB f64 water grids, 201 MB feed
   planes, 268 MB master, staging buffers, 67 M mesh classes).

History worth citing: WET-STROKE (0528a986) cut the feed's terrain and pore costs; WALK-SKIP (1a2a3e7f) and
FREE-WATER (cca1aa03) cut GPU time; TLAS-DIRTY (00f73883) made the TLAS change-only; HANDOFF (e21fd694)
moved frames to Godot on the GPU; APP-LOCKED-ORTHO (ffa99e03) made every live world draw through the core.
None of these touched the pack's lock or its whole-state passes. The peer session's ledger parks
"PRIORITY: a calm frame rate" (`.claude/ledgers/colony-sim.md:59`).

---

## 8. Existing measurement hooks, and the smallest additions

Existing:
- **`HostedStats`** (`hosted.rs:657-722`) via `WorldRenderer.stats()` (`crates/cubarium-godot/src/renderer.rs:781-830`):
  `frames`, `pack_ms`/`packs`, `snapshot_ms`/`snapshots`, `packs_refused`, `free_frames`, `free_uploads`,
  `free_uploads_owed`, `free_wall_ms`, `free_latency_ms`, `rtx_*`, per-pass GPU ms.
- **`CUBARIUM_FRAME_LOG=path`** (`game/world/world_view.gd:1015-1083`): one JSON line per Godot frame with
  `took`, `renderer_frames`, `gpu_ms`, `record_ms`, `free_wall_ms`, `free_latency_ms`, passes — but **not**
  `packs`, `pack_ms`, `snapshots`, `free_uploads`, nor any session numbers.
- **Session `status()`** (`session.rs:134-165`): `tick`, `stepped`, `step_ms`, `feed_ms`, `feed_updates`
  (exposed to Godot). `loop_stages()` (`session.rs:1189`, stages `:1568-1613`) is not exposed to Godot.
- **`CUBARIUM_RENDER_TIMING`** (`pack_timer.rs:66-80`): start-up stages only.
- **`lap!`/`count!` per pack phase** (`pack_timer.rs:1-60`): compiled only with feature `pack-profile`
  (`examples/pack_profile.rs`), so absent from the app.
- `slow()` lines for loop stages ≥ 1 s (`session.rs:1618-1631`).

Smallest additions that would give real numbers in the live game:
1. Frame log: add the deltas of `packs`, `pack_ms`, `snapshots`, `snapshot_ms`, `free_uploads`,
   `free_uploads_owed`, `free_frames`, and `session.status()`'s `tick`, `step_ms`, `feed_ms`. World pictures
   per second = Δ`free_uploads`/s; camera pictures per second = Δ`free_frames`/s; ticks per second = Δ`tick`/s;
   ms per pack = Δ`pack_ms`/Δ`packs`.
2. One new `HostedStats` field: **presenter lock wait** — time from entering `present()` to holding the sink
   lock (`hosted.rs:1269`), sum and max. That number decides root cause 1.
3. Count the whole-path fallbacks: `FreeSubmit.tiles == None` and `remesh` chunk counts (already computed in
   `free_submit`, `free_cam.rs:1095-1112`) and `Carried.full` per pack, into `HostedStats`.
4. Let `lap!` record in release behind an env var (or build the app once with `pack-profile`) and log the
   per-phase pack ms (terrain, stands, animals, plant changes, vines, canopy, glow, stage, free water, pore
   water) every N packs. That names the 0.5 s.
5. Optionally expose `loop_stages()` to Godot, so feed vs step vs hook time per second is in the same log.
