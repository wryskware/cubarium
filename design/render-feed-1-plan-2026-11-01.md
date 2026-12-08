---
design_status: proposal
last_reviewed: 2026-11-01
---
> **Superseded 2026-10-31** by `/home/wrysk/wryskware/cubarium/design/render-feed-plan-2026-11-01.md`: straight to the end state, no stage 1 (Wrysk, `design/renderer-look.md`, "The renderer's architecture").

# RENDER-FEED-1: the build plan for stage 1 of the GPU-resident world

Plan for Wrysk and for the implementers, written 2026-10-31 for 2026-11-01. Nothing was built or
run for it. "Measured" always cites a run; every other number is an estimate and says so.

**Wrysk's decision** (2026-10-31, `design/renderer-look.md`, "The renderer's architecture"):
the GPU-resident world fed by change lists is the render plan, starting with stage 1. In stage 1
the sim sends the cells whose on-screen value changed, and a compute pass writes them into the
GPU's copy of the world. "yeah lets do it". CPU-pack tuning stops once RB-PACK-3 merges; the old
CPU compose stays as the test reference and for the LED cube.

**Scope.** Stage 1 only: the research note's S1 (GPU apply) and S2 (journal feed), done together
as one per-cell display change list
(`/home/wrysk/wryskware/cubarium/design/7_Research/render-feed-2026-11-01.md`, §6, §9). Nothing
visible changes: the GPU's image must stay byte-identical to today's pack.

---

## Summary (one screen)

**The shape.**
1. **Fields at the sim.** When the pack lane is free, the session thread fans out on the sim's
   idle water pool. It compares the water and soil-wetness bytes the journals name against the
   last bytes it sent, and posts only the changed cells (about 550–580 water and 1,100–1,800
   pore cells a tick, measured in §9 of the note). The Mirror and the f64 copies are gone.
2. **One composer.** The pack thread applies those cells to two byte planes it keeps, then
   composes, as today, only the cells whose inputs changed: field cells, edits, and the plant
   and carcass stamps. It keeps `master`, so the list it emits holds exactly the texels that
   changed.
3. **Lists, not bricks.** The packet carries `(cell, texel)` records. The hand-over merges
   lists by cell, newest first. Past 4 Mi records the packet goes whole, as today's
   quarter rule does.
4. **The GPU writes them.** At the version's flip frame the presenter copies the list through
   the `UploadRing` and one compute dispatch stores each texel into the existing 3D volume. The
   GPU then rebuilds only what those cells touched: brick-hierarchy blocks whose occupancy bits
   changed, the roof of columns whose solidity changed, and the water chunks they reach. Sky,
   canopy and glow stay on today's path.
5. **What stays.** The CPU compose (`Packer`) stays as the oracle and, unchanged, for the fixed
   renderer that drives the LED cube and Tachyon. The PackLane, the generations, the hand-over's
   base check and the whole-volume path for loads and resync all stay.

**Packages.** RF1-GPU and RF1-FEED run in parallel (no shared files). RF1-LIST follows both, and
RF1-PROOF runs beside it.

| # | Package | Lane | Merges when |
|---|---|---|---|
| 1 | **RF1-GPU**: scatter kernel, list-driven hierarchy, roof columns, water marks (cubarium-gpu only) | `renderer-worker` (Opus, high) | its GPU tests pass |
| 2 | **RF1-FEED**: field producer, pack-side lanes, no Mirror; packets still bricks | `renderer-worker` (Opus, high) | `pack_oracle --feed` passes, small worlds and World 5 |
| 3 | **RF1-LIST**: lists through the hand-over and presenter to the GPU | `renderer-worker` (Opus, high) | RF1-PROOF's GPU oracle passes |
| 4 | **RF1-PROOF**: GPU readback oracle, World 5 with the GPU sky bake, bench keys | Codex (xhigh) | its mutation check fails as it should |

**Expected gain (estimates).** Basis: the RB-PACK live bench phase medians (audit §14). Stage 1
removes the mirror, free-water and pore-water phases from the pack thread: 28–56 ms of a
137–197 ms pack median. The overlay compose stays (see the risks below).
- Pack median: about 105 / 160 / 105 / 140 ms (dry still / dry orbit / downpour / flood).
- World versions: about 4–7.5 a second, against 3.0–5.5 now.
- The session thread's copy: about 4–8 ms a version, against 29–36 ms measured live.
- RAM: 0.6–1.2 GiB less.
- Camera fps: unchanged.

**Wrysk's open questions.** None blocks stage 1. Two may come up (§9.1).

**Biggest risks.**
1. The gain is modest. The CPU still composes every overlay-dirty cell: 85–93 % of today's
   composed cells don't change (P-02). Which sources mark them is unmeasured.
2. A missed journal mark, or lanes that drift from the shadows, gives a stale picture that only a
   whole-image check sees. The GPU oracle reads back every adopted version.
3. GPU portability and cost:
   - storage writes into the 256 MiB volume may change how fast the primary pass samples it;
   - the roof kernel needs R8Uint storage;
   - new kernels may hit eidolon's 3070 compiler fault (CORE-3070).

---

## 0. Sources and line numbers

Line numbers are at commit `758061be`, branch `rb-pack-3-p32`
(`/home/wrysk/wryskware/cubarium-rb-pack-3-p32`): RB-PACK-3 as it will merge. Between `875772c2`
(the branch's base) and main `59091666`, these crates changed only in
`crates/cubarium-voxel/src/profile.rs` (`git diff --stat`, checked for this plan). So these lines
hold on main after the merge.

| Tag | Absolute path |
|---|---|
| HO | `/home/wrysk/wryskware/cubarium/crates/cubarium/src/sink/gpu/hosted.rs` |
| PR | `/home/wrysk/wryskware/cubarium/crates/cubarium/src/sink/gpu/prepared.rs` |
| SV | `/home/wrysk/wryskware/cubarium/crates/cubarium/src/sink/gpu/voxel.rs` (the `Packer`) |
| SN | `/home/wrysk/wryskware/cubarium/crates/cubarium/src/sink/gpu/snapshot.rs` |
| OR | `/home/wrysk/wryskware/cubarium/crates/cubarium/src/sink/gpu/oracle.rs` |
| FC | `/home/wrysk/wryskware/cubarium/crates/cubarium/src/sink/gpu/free_cam.rs` |
| LT | `/home/wrysk/wryskware/cubarium/crates/cubarium/src/sink/gpu/light.rs` |
| GV | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/voxel.rs` |
| RV | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend/voxel.rs` (`VoxelRenderer`) |
| UP | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend/upload.rs` |
| RC | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend/render_core.rs` |
| MC | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend/mesh_core.rs` |
| WA | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend/mesh_core/water.rs` |
| WB | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend.rs` |
| BR | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/shaders/rcore_bricks.wgsl` |
| WJ | `/home/wrysk/wryskware/cubarium/crates/cubarium-voxel/src/water_journal.rs` |
| SO | `/home/wrysk/wryskware/cubarium/crates/cubarium-voxel/src/soil.rs` |
| WO | `/home/wrysk/wryskware/cubarium/crates/cubarium-voxel/src/world.rs` |
| WH | `/home/wrysk/wryskware/cubarium/crates/cubarium-rules/src/water/host.rs` |

Read for this plan:
- the research note (all of it);
- the render audit
  (`/tmp/claude-1000/-home-wrysk-wryskware-cubarium/56f0ddde-1404-4e20-9b6c-1aba0e4e77ad/scratchpad/render-audit/cubarium-render-audit.html`,
  its text and the `audit/` maps A, B, C; problem numbers P-nn are its register);
- Astra's note (`/home/wrysk/wryskware/cubarium/design/7_Research/astra-render-rethink-2026-10-31.md`);
- the measuring tool at `85e6cd99` (`crates/cubarium/examples/render_delta_count.rs`, `PackTap` in
  its `oracle.rs`) and its run
  `/home/wrysk/wryskware/cubarium/runs/lab/1031-214555-render-delta-count-w5-98f4/run/summary.log`;
- D-0005 and `design/renderer-look.md`, "The renderer's architecture".

---

## 1. What stage 1 is

### 1.1 The texel and why one composer stays

A texel is four bytes (GV:716-725):
- `r` holds material bits 0–1, part bits 2–4 and glyph bits 5–7;
- `g` is the free-water byte;
- `b` is the pore-water byte;
- `a` is the style slot.

The lanes don't mean the same thing in every cell, so the plan keeps one composer (the pack's
`overlay`, SV:3439-3552) rather than letting the GPU merge lanes from two producers:
- **Plants and animals stand only in air** (`overlay` returns `None` on any solid cell,
  SV:3445-3447; only `Air` is not solid, `crates/cubarium-voxel/src/material.rs:278-280`). There
  `b` is not pore water. It is the canopy plant byte (SV:3545-3549), the sleep pose (SV:3471) or a
  ghost's byte (SV:3487, 3500).
- **Some draws depend on the water byte.** A shrinking plant ghost is drawn only in dry air
  (`t.dry().then_some(..)`, SV:3501), so a water change there changes `r`, `b` and `a` too.

A per-lane scatter fed by the sim alone would draw those cells wrongly. So:
- the sim sends **field bytes** (water, pore);
- the pack thread composes **whole texels** for every cell whose inputs changed;
- the GPU stores whole texels. No read-modify-write is needed on the GPU.

### 1.2 Byte identity

`texel_of` (SV:4298-4322) packs a cell from its f64 free and pore water. The water byte is a pure
function of the free water: `water_byte` (SV:4274-4277) calls the same `pack_glyph` (GV:767-), and
`g == 0` exactly when the cell is dry. The pore byte is `pore_byte` (SV:4281-4286), zeroed for a
non-porous material. So "quantise first, then pack" gives the same bytes. RF1-FEED adds
`texel_of_bytes(mats, m, water_b, pore_b, part, glyph, slot)` and makes `texel_of` quantise and
call it, so both modes share one packing rule. A property test pins the equality (§8, RF1-FEED).

### 1.3 The measured counts, and a caveat

Measured (§9 of the note; job `1031-214555-render-delta-count-w5-98f4`, World 5, 60 dry and 60
rain ticks, medians a tick):

| Layer | Changed | Notes |
|---|---|---|
| Whole texel | 3,683 dry, 4,142 rain | 29–33 KB as a list |
| Water byte | 583 dry, 555 rain | |
| Pore byte | 1,084 dry, 1,832 rain | the texels' pore lane: 2,791 dry, 3,445 rain |
| Fauna texels | 1,602 dry, 1,510 rain | |
| Plant texels | 361 dry, 328 rain | |
| Style byte | 325 dry, 217 rain | |

- **Spikes:** the 10-tick window's p95 is 104,759–130,580 texels. Single ticks reached 98,147,
  102,851 and 107,992 (`render_delta_count.csv`).
- **Caveat.** The tap was a `Packer::new` that `configure` never ran on (`PackTap::for_config`
  at `85e6cd99`). Its animals were stamped into texels and its plants drawn without the plant
  pass.
- **The app differs.** `configure` (SV:2622-2647) sets `figures` from `[figures] animals`, whose
  default is `Models` (`crates/cubarium/src/voxel/figure.rs:70-76`). The app then stamps only
  carcasses and specimens (`rebuild_without_living`, SV:2850-2866).
- **So the app's lists are smaller** than the tap's by most of the 1,500–1,600 fauna texels a
  tick. Sizes below use the tap's counts as an upper bound.

---

## 2. The producer (plan item 1)

### 2.1 Where, on which thread, at what point

**Where and when.** The producer runs in `LiveHook::post` (HO:3089-3104), on the session loop
thread:
- after `lane.claim()` succeeds and before `lane.post`;
- at a period end, after `Sim::step` has returned, so the world is stable (audit map A,
  invariant 5).

**On which threads.** It fans its work out on the sim's water pool, the process-global rayon pool
`cubarium_rules::water::host::pool(threads)` (WH:1364-1380). The pool is idle between steps.
- If the hook can't reach that pool cleanly, it gets a pool of its own, of the same size and built
  once.
- Never rayon's global pool, which the sky bake (`sky_pool`, LT:474-487) and the meshers don't
  share.

**Once a version, not every tick.**
- When the lane is busy, nothing runs. The tick stays owed, as now (HO:3093).
- Meanwhile the write-time journals accumulate the union of every change, in fixed memory: 1 MiB
  of column marks plus at most 64 sealed versions a channel (WJ:68, WJ:148-157).
- At sim speed 10×, ten ticks a period meet one post, and its lists hold the union.
- The only production readers of the two journals are the render path: in main's index (graft),
  `free_water_changes_since` and `soil_water_changes_since` are called only from tests. So one seal
  a channel a post never expires a key.

Rejected alternatives:
- **Every tick on the session thread:** it pays the comparison 10–20 times a second whatever the
  pack can take, and needs list merging and memory bounds that the journals already give.
- **On the pack thread:** it would have to read the live world while the sim writes it, or keep
  today's f64 copy.

### 2.2 What it compares, and what that costs

The producer keeps the **shadow** of what it last sent:
- **Water.** A dense byte per cell in texture order (64 MiB at World 5), plus a bit set of cells
  whose shadow is non-zero (8 MiB).
- **Pore water.** Row ranges per column, `PoreSeg` (SV:2141-2181), today's pack-side form. Its
  size depends on the soil: a few MiB, estimated.

On each post, in one parallel scope on the pool:

1. **Water.** Ask `free_water_changes_since(key)` (WJ:352-398).
   - **Which cells:** the cells of the bricks the journal names, while those are fewer than the
     wet cells (SV:3992-4001 keeps today's rule). Otherwise the wet set (`wet_cells`, WO:358)
     together with the cells whose shadow byte is non-zero (water that just left).
   - **When to read everything:** when the answer is `None`, or the wet set is not trusted (a
     loaded world not yet stepped).
   - **The test:** for each cell, `water_byte(free[c]) != shadow[t(c)]` emits a record and updates
     the shadow.
2. **Pore water.** Ask `soil_water_changes_since(key)`. For the brick columns it names, or for
   every column when the answer is `None`, dense, `all`, or the world is new:
   - read the column's fills with `column_fills` (SO:669-695);
   - diff them against the shadow's ranges with `pore_diff` (SV:2157-2181);
   - emit a record for each cell of each row range whose byte moved, and keep the new ranges.

   Columns are independent, so they share out across the pool. A column whose range layout
   moved replaces its own list: keep per-column storage, not one flat array.
3. **The rest of the snapshot, at the same time.** The copier's terrain, flora and fauna parts
   (SN:392-453, 538-575) run as parallel tasks in the same scope, as below.

**Cost of the comparison** (the brief's 300,000–470,000 raw soil changes a tick). It is a column
pass, not a cell pass. The soil holds a fill per bucket run, so one changed bucket changes every
row of its run.
- **Today, measured.** The pack's pore phase re-reads 145,728–205,888 columns a pack in
  17.3–26.5 ms p50, on one thread: about 120 ns a column (RB-PACK live bench, audit §14 and map B).
- **On the pool, estimated.** With about 10 threads: 2–3 ms.
- **Water, measured today:** 5.9–7.6 ms on one thread, 21.4 in the flood. That includes the scan
  of 1,048,576 words for cells that held water (SV:4064-4076).
- **Water, estimated on the pool:** 1–2.5 ms.
- **Two seals, estimated:** each scans 262,144 column words under the history mutex (WJ:265-332),
  about 0.2–0.5 ms each.
- **Producer total: 3–6 ms wall time a post (estimate).**

**Cost of the whole post.** The scene parts run alongside, and the longest of them is the grounds:
3.7–3.8 ms (copy-part medians at `a972d3c7`, audit map A §5). Covers take 3.5–3.6, stands 1.7–1.8,
animals 0.2.
- **New, estimated:** a post takes about **4–8 ms** of the session thread.
- **Today, measured:** 29–36 ms mean per copy live (RB-PACK bench, audit §14); 15.2–17.6 ms
  median in RB-PACK-2's oracle timing.

**Output.** `FieldDelta { water: Cells<u8>, pore: Cells<u8> }`. Each is `at: Vec<u32>` (texture
order, `(z·h + y)·w + x`, unique) plus `val: Vec<u8>`. It travels in the snapshot buffer and keeps
its capacity across fills.

### 2.3 The pack side's lanes

`FieldLanes { water: Vec<u8>, pore: Vec<u8> }`, 64 MiB each at World 5, replaces the `Mirror` in
`PackSide` (PR:957-980).
- **Applying a delta.** `PackSide::prepare` applies the snapshot's delta once, where it now calls
  `mirror.apply` (PR:1067), guarded by an `applied` flag. It writes each record into its lane and
  marks the cell dirty.
- **Composing.** Compose reads `(material, water[i], pore[i])` through `texel_of_bytes`.
- **The view.** The pack's `VoxelView` becomes terrain-only (`VoxelView::of_terrain`, WO:326),
  with empty `free` and no soil. A missed reader of water then fails loudly in tests instead of
  reading stale water.
- **Who reads water today.** Checked: on the pack path only the compose sites read `view.free`
  and `view.pore`: SV:3465, 3476, 3486, 3499, 3545, 3900-3902, 4186, and the water discovery at
  SV:3974-4077. Weather column tops read material only (`surface_y`, WO:520-524), and so does
  the sunvis snapshot.

**Why the lanes are separate from `master`.** `master`'s `b` byte holds a plant byte in air
cells. A cell that turns from air to soil with a pore byte of 0 would send no record, and would
then compose with the old plant byte. A lane of its own avoids that.

**Lanes equal shadows by construction.**
- **At install.** `LiveHook::installed` (HO:3108-3154) builds both from the live world at the
  same tick as `stage_world` (HO:3122). That quantises every cell and every column: about
  30–80 ms on the pool (estimate), on top of the install's existing whole pack on the session
  thread (P-25).
- **After install.** Every delta reaches the pack: the lane never drops a posted snapshot
  (HO:279-282).
- **A stale snapshot,** one of another generation, belongs to a world the next install replaces.
  Its lanes go with that world.
- **Checks.** RF1-FEED's oracle holds lanes to the live world each tick, and a debug assertion
  samples them.

`Delta`'s wet count and bits stay. `set_wet` follows `master`'s `g` byte, which equals the water
lane after every compose. So `self.wet` (SV:4250) and the water layer's visibility work unchanged.
In lane mode the scan of those bits for discovery is skipped.

### 2.4 Terrain

Terrain stays on today's path:
- the copier shares the material `Arc` and the dirty-brick list (`refresh_terrain`, SN:663-710);
- the pack patches edited cells (`patch_terrain`, SV:3685-3855);
- relaid soil columns reach the producer because the soil journal marks the whole column
  (SO:989).

`patch_terrain`'s pore re-read becomes a no-op in lane mode.

RF1-FEED also fixes P-09, since it rewrites that path: drop the snapshot's old `Arc` before
`refresh_terrain`. Otherwise continuous digging copies 64 MiB on the session thread at every post.

### 2.5 What replaces SnapshotCopier, Mirror and PackLane, and what survives

| Today | Stage 1, in the app (the hosted renderer) |
|---|---|
| `SnapshotCopier` free water (SN:455-498), pore bricks (SN:501-533), buckets (`soil_into`, SN:534-536, 595-656) | `FieldFeed` (new). The copier keeps terrain, flora, fauna and scalars as `fill_scene`, its parts run in parallel |
| `Mirror` (SN:766-998): 512 MiB of f64, wet set, a soil copy, the hint | `FieldLanes` (128 MiB of bytes) and `FieldDelta` |
| `PackLane` (HO:252-342) | **unchanged**: one posted snapshot, one spare, claim / post / wait / poke / done |

These survive unchanged:

| Mechanism | How it carries on |
|---|---|
| **Version** | Packet `seq` and `base`; a packet applies only on its base (PR:809-821) |
| **Generation** | Snapshots and packets carry it; stale ones are dropped (HO:1312; PR `claim`, `place`, `give_back`) |
| **Back-pressure** | `claim` refuses while a snapshot waits. Nothing is copied or compared then; the journals keep the union |
| **Bounded memory when the GPU falls behind** | Lane: one snapshot. Hand-over: one packet, its list merged by cell. Past `LIST_CAP` the packet goes whole from `master` (§4.6). Presenter: one version pending (`may_adopt`, PR:1649-1658). GPU: one list buffer, no larger than the cap |
| **The sim at 10×** | One post a period; lists hold the union of the period's ticks. Measured window-10 size: texel changes median 23,335–27,114, p95 104,759–130,580, under 1.1 MB as records |

The fixed renderer, the oracle's `through_snapshots` and `Stager` (SV:1783-1923) keep
`SnapshotCopier` and `Mirror` exactly as they are.

---

## 3. Plants and animals before stage 3 (plan item 2)

- **Plant stamping stays on the CPU and emits into the list.**
  - The stand pass (`sdelta::rebuild`) restamps changed stands.
  - `fill_delta` marks each stand's dirty cells and its x neighbours, and the plant cells of moved
    canopy columns (SV:4106-4133).
  - Compose then keeps the texels that changed (SV:4171-4207).
  - Those texels go into the list.
- **Style slots and the style table are unchanged.**
  - A slot is reference-counted against `master`: `release` the old slot, `acquire` the new
    (SV:4215-4238).
  - The 256-slot table (16 KiB) travels whole in every packet (PR:478-532, `styles`), flips with
    its texels, and is uploaded when its key moves.
  - In a merged list, an older record's slot is still valid. A slot is released only when no
    texel in `master` uses it.
- **The list's texel is `master[i]` after the palette pass.** The palette loop sets the slot on a
  copy (SV:4229-4238), not in `changed`, so the list must read `master` for each changed cell.
- **Animals.**
  - Living animals are figures in the app: pose records through the existing figure track
    (PR:1484-1493). They are unchanged.
  - Carcasses and specimens stay stamped and reach the list like plants.
  - The pose table travels as today.
- **The plant pass's list** (`PlantList`, plant list 3.3–10.2 ms a pack, measured) and the
  `gather_delta` renumbering (P-06) are unchanged. Stage 3 removes them.
- **Sizing against the spikes.** A plant step of about 100,000 texels is:
  - about 0.8 MB of records;
  - about 1 ms of list work on the presenter (estimate);
  - microseconds of GPU scatter (estimate).

  Its CPU cost is the plant step itself (0.6–1 s, P-05), which stage 1 doesn't change. The flood
  window's 224,418 changed texels a pack (measured, RB-PACK bench) make 1.8 MB.
- **The compose cost that stays.**
  - Today 39,055–84,502 cells are composed a pack and 2,759–7,123 change (measured, audit P-02).
  - The water and pore marks are already exact: water compares against `master`'s `g`
    (SV:4048); pore compares row ranges (`pore_diff`). So stage 1 doesn't shrink the unchanged
    part.
  - That part comes from the overlay marks: fades (SV:4134-4137), canopy columns, stand
    neighbours, holds, vines, carcasses before and now.
  - RF1-FEED adds a count per source so the first bench splits it (§7).
  - Tightening those marks is CPU-pack tuning, which stops by Wrysk's direction. Stage 3 removes
    the stamping that causes them.

---

## 4. The GPU side (plan item 3)

### 4.1 The resident world

- **The volume.** The existing `Rgba8Uint` 3D volume (`world[0]`, RV:918) stays the GPU's world,
  so every draw pass reads what it reads now. The hosted renderer creates it with
  `STORAGE_BINDING` added to its usages (`plane()`, RV:1723-1747, today `TEXTURE_BINDING |
  COPY_DST | COPY_SRC`).
  - `rgba8uint` is a core WebGPU storage format for write-only access, and 3D storage textures
    are core too.
  - The fixed renderer's volume keeps its usages.
- **No separate texel buffer.** The note's §3 suggested a buffer of words plus a
  buffer-to-texture copy. That is needed only when lanes are written separately. Whole-texel
  records store straight into the texture.
- **The list buffer.** A device-local `STORAGE | COPY_DST` buffer. It grows to the largest list
  seen, never past `LIST_CAP` × 8 B = 32 MiB.

### 4.2 The scatter

`shaders/texel_scatter.wgsl` (new):
- one invocation per record `(cell u32, texel u32)`, workgroup size 256;
- a second grid dimension past 65,535 groups;
- the cell is turned into `(x, y, z)` in texture order, and `textureStore(world, xyz,
  vec4(t & 255, t >> 8 & 255, t >> 16 & 255, t >> 24))` stores it (little-endian, as
  `VoxelTexel` is laid out).

Cells are unique within a list (§4.5), so no two invocations write one texel.

**Cost (estimate).** A 100,000-record list reads 0.8 MB and writes 0.4 MB of texels: well under
0.1 ms on the 5080. A capped 4 Mi list is about 1 ms.

### 4.3 The upload path and the flip

**The upload, through the `UploadRing`.**
- The list travels like the brick payload does today:
  - `VoxelGpuSink::adopt` stages it into the renderer's store (`renderer.stage`, PR:1499-1540);
  - the version's flip frame takes the pack (`ring.record()`, RV:1829-1870);
  - `record_inner` writes it.
- The new branch sits beside the brick branch (RV:2033-2058). It writes the records into the
  frame's mapped `UploadRing` slot through a new `Upload::buffer(encoder, dst, offset, bytes)`
  (UP). That reserves ring room, or a one-shot spill buffer as `texture_rows` does (UP:381-416),
  then `copy_buffer_to_buffer`s into the list buffer and dispatches the scatter in the same
  encoder.
- Not `Queue::write_buffer`: that is a second copy and an allocation each call (note §3).

**One version, one flip.** The structure is RB-UNTANGLE-4's, unchanged:
- while meshes stage, frames are held and no upload-only frame runs (FC:1086-1121, RV:1860-1866);
- the flip frame's upload-only frame carries the list;
- `commit_meshes` flips the meshes;
- then the derives below run.

Texels, classes, caps and meshes of one version appear together.

**Frame bounds:**
- a flip carries at most `LIST_CAP` = 2²² records (32 MiB). That is half of today's largest brick
  flip (a quarter of the volume, 64 MiB, audit §13) and one `SLICE_BYTES` (RV:1683);
- larger lists go whole (§4.6), and the whole path slices 32 MiB a frame as now;
- one scatter dispatch a flip, plus the derive dispatches.

### 4.4 What the GPU derives in stage 1

**Finding what changed: on the presenter, at adoption.** `adopt` applies each record to the
presenter's texel twin (`packer.delta.master`, PR:1465). Kept in stage 1, see §5. Before it
writes, it compares the old texel with the new and collects three sets, sorted and unique:
- **blocks:** the 4³ hierarchy blocks where `bits(old) != bits(new)`. `bits` is the shader's rule
  (BR `bits()`: solid, drawn part, sun stop, water in an open cell), copied to Rust and tested
  against the shader;
- **water columns:** where `g` changed or solidity (`r & 3 != 0`) changed;
- **roof columns:** where solidity changed.

That is O(list), microseconds for typical lists. The sets ride with the staged list in `Carried`
until the flip. At the flip, `RenderCore::record_feed(gpu, encoder, &FeedDerive)` (new, RC)
records:
1. **The brick hierarchy, by list.** New entry points `level1_list` and `level2_list` (BR) read a
   storage buffer of block ids: one invocation per changed 4³ block, then one per unique 16³
   parent.
   - It replaces `brick_tiles` (FC:942-962) and the region table (RC:1463-1496), which has
     `MAX_REGIONS` = 64 (RC:699).
   - Today about a thousand scattered bricks make hundreds of x-runs. That is over 64, so most
     adoptions likely rebuild every brick and mark every water chunk stale (RC:2900-2905). The
     number of such adoptions is unmeasured: RF1-LIST counts it (§7).
2. **The roof, by column.** The new `rcore_roof.wgsl` walks each listed column top-down. It writes
   the gap to the nearest solid above, clamped to 255, 0 under open sky, into the R8Uint roof
   texture by a storage write. That is `roof_table`'s rule (SV:4332-4348).
   - Solidity is `r & 3 != 0`, which equals `is_solid()` for every material today: codes 0–8,
     built walls packed as 2 (GV:740-760). A test iterates every `Material` variant, so a new
     material that broke this would fail.
   - Not every adapter offers R8Uint storage. The device already asks for
     `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` (WB:366), and RF1-GPU checks the format's allowed
     usages.
   - Where it is missing, or the shader fails to build, the hosted packets keep sending the CPU
     roof as today, the old path unchanged.
   - It ends P-03 for the roof: a dig no longer copies the 64 MiB roof plane into the packet
     (PR:1148-1166).
3. **Water surfaces.** `water_layer.mark_tiles` (WA:974) takes a one-column `TileBox` for each
   water column. That keeps its own `EDIT_REACH` widening and wrap rules.
4. **Sky-cut.** As `encode_patch` invalidates it now (RC:1526-1537), from the pack's
   `CoreTerrain` boxes.

**Staying on today's path:**
- **sky:** the pack's `SkyWorker` bakes it on the GPU in the app (SV:451), then the plane goes
  whole in the packet when a bake lands, and the presenter copies the noted boxes;
- **canopy and glow:** whole planes when their keys move;
- **mesh classes and chunk meshes:** the pack's `MeshPrep` from `master` (PR:1169-1200); the
  presenter's `stage_classes` from the twin (MC:1928-1941, FC:1057);
- **the style table, plant list, poses and figures.**

None of these came out easier on the GPU in stage 1.

**Withheld frames (P-23).** Today a withheld frame that uploaded makes the next drawn frame rebuild
every brick and mark all water stale (FC:1155-1160, 1194-1197). With derive sets, a withheld frame
adds its sets to a union, and the next drawn frame applies the union.

### 4.5 The hand-over with lists

- **The packet.** `Prepared.voxels` / `carried` (PR:488-498) becomes either
  `List { cells: Vec<u32>, texels: Vec<VoxelTexel> }` (sorted by cell, unique) or
  `Whole { voxels, stage }`.
- **Building the list.** The pack takes `delta.changed`'s cells, which are already unique through
  `dirty_bits` (SV:4174-4207), sorted, with texels from `master`.
- **Merging.** `absorb` (PR:554-621) merges two sorted lists, the newer record winning, in place of
  `carry_displaced` (GV:2137). Each record holds its cell's value at its packet's publish, and the
  newer packet is later. So the union is the state at the newer packet.
- **Base check, give-back, recycle, generation reset and `MAX_SPENT`:** unchanged.

### 4.6 Resync: a whole re-upload

| When | How |
|---|---|
| **Load or install** | Unchanged. `stage_world` on the session thread composes the whole world (HO:3122). The whole volume slices into the back image over 8 frames, then one GPU copy (RV:2002-2023). The first core build rebuilds the hierarchy whole and marks all water stale. A whole packet still carries the CPU roof plane. |
| **A list past `LIST_CAP`** (a merged backlog, a global sat-zone move) | `Handover::publish_with` (PR:718-733) makes the packet whole from `master`, as its quarter rule does now. The presenter swaps it into its twin and slices it. |
| **Device loss** | Today there is no recovery: `check_alive` reports the loss (WB:433-441, 556) and the frames fail. Stage 1 keeps the presenter's twin, the complete CPU image of what the GPU held. So a recovery is a new renderer and core, restaged from the twin as `stage_replacement` already does for a zoom (SV:602-633), then sliced. Wiring that recovery is a separate engineering follow-up; stage 1 removes nothing it needs. |

### 4.7 Portability

- **The hosted app only.** The new kernels run on the hosted renderer: the Godot app on the
  desktop's 5080 and 5090, and eidolon's 3070.
- **The fixed renderer is untouched,** and it is what drives the LED cube and Tachyon:
  - `run_voxel --sink gpu` builds a non-hosted `VoxelGpuSink` with `pack_beside`
    (`crates/cubarium/src/voxel/mod.rs:2423-2441`);
  - its target is `GpuTargetKind::Shim` when the shim's socket exists
    (`crates/cubarium/src/sink/gpu/target.rs:14-27`);
  - the shim takes finished frames only (`crates/cubarium/src/sink/shim.rs`, `Payload::Cube` /
    `Ring`).
- **eidolon's 3070** (driver 615.78: render-core compute shaders crash its compiler, CORE-3070).
  RF1-GPU compiles the new pipelines there early. If pipeline creation fails, the hosted sink
  keeps today's brick path. That path stays in the code anyway, for the fixed renderer.

---

## 5. Deletions (plan item 4)

**Deleted outright** (code only the app used):
- **On the pack side:**
  - `PackSide.mirror` and its `apply`, `views`, `hint`, `packed` calls (PR:957-980, 1067,
    1080-1081, ~1245);
  - `PackSide.owed: BrickOwed` (PR:963-964, 1398-1400);
  - the brick payload of incremental hosted packets, and `carry_displaced` if absorb was its only
    caller (GV:2137).
- **In adoption:**
  - `adopt`'s brick branches: the quarter refusal, `apply_upload` into the twin, `patch_whole`, and
    `write_upload` of owed bricks (PR:1452-1457, 1468, 1514-1520, 1534-1539);
  - `VoxelRenderer::bricks_would_go_whole` and `store_holds_waiting_whole` (RV:564-), if nothing
    else calls them;
  - `publish_with`'s brick-quarter test (PR:723-729), which becomes the list cap.
- **For hosted list versions:** the whole roof plane in incremental packets, where the GPU derives
  the roof (PR:1148-1166, P-03); the region-cap whole rebuild of the hierarchy and of every water
  chunk (RC:2900-2905).
- **Dead parameters left from the pore sweep,** in a short docsweep: `PORE_SWEEP` (SN:72),
  `SnapshotCopier::new(_sweep)` (SN:331), and `through_snapshots(sweep)` (OR:215) (P-35).

**Bypassed in the app, kept for the fixed renderer, `stage_world` and the oracles:**
- `SnapshotCopier`'s water and soil paths (SN:455-536, 595-656);
- `Mirror`;
- `fill_delta`'s water and pore discovery (SV:3974-4105);
- `Delta`'s pore ranges (SV:2091-2137, 2263-2376);
- `write_upload` / `apply_upload` (GV:2055, 2098);
- `Upload::bricks` (UP:470-523);
- the brick branch of `record_inner` (RV:2033-2058);
- `brick_tiles` (FC:942-962) and `record_tiles_typed` (RC:2886-2909).

**Kept, and why:**
- **The CPU compose** (`Packer`: `overlay`, `texel_of`, `fill_full`, `fill_delta` in view mode,
  SV:3439-4322). It is the oracle's full side, the fixed renderer's pack, `stage_world`'s first
  pack, and every capture tool's.
- **The pack's `master`** (256 MiB): the exact diff that keeps the list tight, the reference count
  of the style slots, mesh-class change detection (SV:4226), and the source of a whole resync.
  It goes when stage 3 takes plants and carcasses out of the texels.
- **The presenter's twin** (256 MiB): classes for staged meshes (`stage_classes` from the twin,
  FC:1057; the first mesh build, FC:1262), the derive sets at adoption, the device-loss restage,
  and the oracle's reference. It goes once classes come from terrain alone (stage 3) or travel in
  the packet.
- **The whole-volume path**: whole packets, `make_stage_copy`, slicing, the back image (256 MiB of
  VRAM), for loads and resync.

**Memory (World 5).**

| | |
|---|---|
| **Leaves the app** | The Mirror's free grid (512 MiB), its `in_set` (8 MiB) and its `set` (8 B per cell ever wet), and its soil copy (36 MiB or more) |
| | The soil copy in each of the 2–3 snapshot buffers, and `free_all` (512 MiB after an untrusted load, P-10) |
| | `Delta`'s pore ranges and the wet scan; the staging store's brick payloads; the 64 MiB roof plane copied into each dig packet |
| | **Estimate: 0.6–1.2 GiB** |
| **Added** | The producer's shadows: about 72 MiB plus the pore ranges. The pack's lanes: 128 MiB. The list buffer: up to 32 MiB of VRAM |
| | **About 0.2 GiB** |

---

## 6. Correctness (plan item 5)

**What a GPU image built from lists must equal.** A whole CPU pack of the live world at the same
tick, compared by readback.

### 6.1 RF1-FEED's CPU oracle (packets still bricks)

`PackOracle::through_feed()` (OR) and `pack_oracle --feed` run each tick:
- **Change-only side, as the app now packs.** It goes through `FieldFeed` and the scene copier
  into two rotating snapshot buffers, as `PackLane` rotates them, then the lanes, then `Packer` in
  lane mode.
- **Full side, unchanged.** `full_only` packs the live world with f64 water (OR:362-481).
- **The compare.** Every texel resolved through its palette (`resolved`, SV:2682-2689; `compare`,
  OR:637-673); the roof, glyphs, sky, canopy and glow planes as today; the plant list and poses.
- **And on top:** the pack's lanes equal a fresh quantisation of the live world, cell by cell.
  This separates a feed bug from a compose bug.

### 6.2 RF1-PROOF's GPU oracle

A `FeedOracle` in OR (inside the crate, so it can reach `PackSide`, `Handover` and the split sink),
driven by `crates/cubarium/examples/feed_oracle.rs`. It runs the app's own pieces, one thread at a
time and in a seeded order:
1. The live sim, loaded as `pack_oracle --save` loads it, with the app's sim settings.
2. `FieldFeed` and the scene copier, into rotating snapshot buffers.
3. `PackSide::prepare`.
4. `Handover::publish_with`, with seeded takes, skips and give-backs, so lists merge and some cross
   the cap.
5. The split sink's `adopt`, then the presenter's own `free_submit`, headless, so the flip and the
   derives are the app's.
6. Readback of the volume, the roof, and the l1 and l2 textures.

It compares at each adopted version:

| Compare | Against |
|---|---|
| GPU volume | the presenter's twin and the pack's `master`, byte for byte |
| `master` resolved | the full CPU pack of the live world at that version's tick |
| GPU roof | `roof_table` of the live material |
| GPU l1 and l2 | an independent Rust OR of `bits()` over the full pack's texels |
| Pack lanes | the live world, quantised |
| Planes, plant list, poses | as `pack_oracle` compares them |

On a mismatch it reports the first cell and its four bytes on each side.

**Independence, after P-31's lesson.** Any bug in code both sides share is invisible. Here the two
sides share `overlay` and `texel_of_bytes`, as today. Everything new is not on the full side: the
producer, the lanes, the list merge, the scatter, the list-driven hierarchy, the roof kernel.
- Its l1/l2 reference is the oracle's own Rust; its roof reference is `roof_table`.
- It is written by a different model (Codex) from the implementers (Opus).
- **Mutation check:** dropping one record from one list (a doc-hidden test accessor on `Prepared`)
  must make the run fail.

**The sky is baked on the GPU, as the app does.**
- **Why.** `Packer::new` gives the oracle's packers a CPU sky worker (SV:2595). On World 5 that
  bake took 476 s (`render_delta_count` run log, "sky plane in 476 s") and under load blew the old
  120 s wait (P-32).
- **The change.** The oracle hands both packers `SkyWorker::spawn_on(gpu)` (LT:655-661), as the
  sink does (SV:451). RF1-FEED adds that switch.
- **Measured GPU bakes:** 5.2 s for 512 × 128 × 512 on the 5080, against 123.6 s on the CPU (merge
  `d1876715`'s A/B, note §4).
- **World 5 estimates:** 10–20 s for the sky. A 120-tick run (60 dry, a shower, 60 rain), with a
  full pack each compared version and a 256 MiB readback, takes **minutes**: roughly 5–15.

**Small worlds.** The existing rigs and saves: torus seams, a dig and a build, a shower, a plant
step, a flood pulse. They are seeded, with every hand-over order the RB-UNTANGLE tests use.

**What it cannot see:**
- the real threads' timing; the existing lane and hand-over tests cover that;
- 4K frame cost;
- the fixed renderer, whose code is unchanged.

---

## 7. Measurement (plan item 6)

All runs are labd jobs: `scripts/render-bench/submit.py`, the real game hidden, World 5, the 5090
lane, 160 × 90, four windows.
- **B0:** main right after the RB-PACK-3 merge. This is the baseline: the last live bench was at
  `e8130881`, before RB-PACK-2 and RB-PACK-3.
- **B1:** after RF1-FEED.
- **B2:** after RF1-LIST.

**Keys:**
- existing keys:
  - `world_versions_s` (adoptions), camera fps, sim ticks/s and step;
  - pack p50, mean and max, and phase medians (`CUBARIUM_PACK_LAPS=1`);
  - the copy (now the post: producer plus scene), `whole_paths`, and per-pass GPU means;
- new from RF1-FEED:
  - producer ms;
  - `#dirty` per source (terrain, water, pore, stands, canopy, fades, holds, carcasses, vines,
    overflow);
  - `PackLaps::ROOM` raised (HO:775), since 61 of its 64 names are taken (audit F12);
- new from RF1-LIST:
  - list records (p50, p95, max) and bytes;
  - scatter GPU ms (timestamp) and derive blocks;
  - `region_cap_rebuilds` today (B0) against none after;
  - RSS.

**Expected numbers** (estimates from the RB-PACK live bench, audit §14, minus the phases stage 1
removes). Each "now" figure is measured.

| | Dry still | Dry orbit | Downpour | Flood |
|---|---|---|---|---|
| Pack p50 now | 137 | 187 | 137 | 197 |
| Removed: mirror + free water + pore water (phase p50s) | 4.4 + 7.6 + 18.1 | 3.7 + 6.6 + 17.3 | 3.5 + 5.9 + 21.3 | 8.1 + 21.4 + 26.5 |
| **Pack p50 expected** | **~105** | **~160** | **~105** | **~140** |
| Pack mean now / expected | 181 / ~150 | 247 / ~220 | 160 / ~130 | 218 / ~160 |
| World versions/s now | 4.25 | 3.50 | 5.52 | 2.98 |
| **World versions/s expected** (busy share 77–95 %, capped by sim ticks) | **~5–6.5** | **~4–4.5** | **~6.5–7.5** | **~4–6** |
| Copy (post) ms now / expected | 36.3 / ~4–8 | 32.7 / ~4–8 | 33.1 / ~4–8 | 28.8 / ~4–8 |
| Sim ticks/s now / expected | 9.5 / ~10–10.5 | 14.8 / ~15–16 | 9.6 / ~10–10.5 | 3.0 / ~3 |
| Camera fps now / expected | 54.6 / same | 57.2 / same | 54.7 / same | 42.8 / same |

Notes:
- Phase medians don't add up to the pack median, so these are rough.
- The upload lap (brick writes, 4.6 ms in the flood, measured) also goes.
- Most of what remains is the overlay compose (35.9–88.1 ms), the plant list and gather, ground
  marks, vines, the stand loop, glow ease and the terrain/effects lap. That is stage 3 and stage
  4's work.
- The flood's real changes (224,418 a pack) still cost compose time.
- On the GPU, each adoption stops rebuilding the whole hierarchy and every water chunk once over
  64 regions. That saving is unmeasured; `region_cap_rebuilds` in B0 sizes it.
- The 4K budget on the 5080 (P-39) is not measured here.

---

## 8. Packages (plan item 7)

Order: **RF1-GPU ∥ RF1-FEED → RF1-LIST ∥ RF1-PROOF → B2.**
- RF1-GPU touches only `crates/cubarium-gpu`; RF1-FEED only the `crates/cubarium` sink. They share
  no file.
- RF1-LIST touches files RF1-FEED touched, so it follows it.
- RF1-PROOF touches only `oracle.rs`, a new example and the bench scripts. It starts once RF1-FEED
  has merged, and RF1-LIST must not edit `oracle.rs`.
- Each merge leaves the app working:
  - RF1-GPU adds capability that only its tests use;
  - RF1-FEED changes the feed and keeps brick packets;
  - RF1-LIST switches the transport;
  - RF1-PROOF is a tool.

**Why RF1-FEED and RF1-LIST are two packages.** RF1-FEED's result can be proved with the CPU oracle
alone. A combined package would debug the feed and the transport through one GPU readback.

**For every brief:** builds, GPU suites, World 5 runs and benches are labd jobs. Timing goes on the
5090; the 5080 takes only small proven checks. Workers write the spec, submit it when the brief
says so, and hand back. No worker call waits more than 5 minutes. The commit message is the report.

### RF1-GPU: the GPU apply (cubarium-gpu)

- **Interface:**
  - `Carried { full, bricks, cells, derive }` (GV:1948-1955): `cells` non-empty means list mode,
    `voxels[k]` is the texel of `cells[k]`, and `derive: Option<FeedDerive>`;
  - `VoxelRenderer` gets a `scatter` option at build (STORAGE_BINDING on the volume) and
    `can_scatter()`;
  - a list branch in `stage` / `record_inner`, using a new `Upload::buffer` (UP);
  - `RenderCore::record_feed(gpu, encoder, &FeedDerive { blocks, water: &[TileBox], roof_cols,
    terrain })`;
  - `roof_storage_ok()`;
  - doc-hidden readbacks `read_volume`, `read_roof`, `read_bricks`;
  - `pub fn occupancy_bits(VoxelTexel) -> u32`, the Rust twin of BR `bits()`.
- **Files:**
  - `crates/cubarium-gpu/src/voxel.rs`;
  - `crates/cubarium-gpu/src/wgpu_backend/{voxel.rs, upload.rs, render_core.rs}`;
  - `crates/cubarium-gpu/shaders/{texel_scatter.wgsl (new), rcore_roof.wgsl (new),
    rcore_bricks.wgsl}`;
  - tests under `crates/cubarium-gpu`.
- **Lane:** `renderer-worker` (Opus, high).
- **Test pass** (`test-author`, from these requirements):
  - **Scatter:** any list of unique cells, including the first and last cell, partial edge
    bricks, an empty list and one past a ring slot (spills), leaves exactly the CPU write of that
    list. Cells off the list are unchanged.
  - **Hierarchy:** after any edits, the list-driven patch over the blocks whose bits changed
    equals a whole rebuild from the same volume, including dimensions that aren't multiples of 4
    or 16. `occupancy_bits` equals the shader's level-1 result for every byte pattern of `r` and
    zero or non-zero `g`.
  - **Roof:** after any solidity edits, the roof kernel on the changed columns equals `roof_table`
    over the whole material, for columns that are all solid, all open, opened to the sky by a dig,
    deeper than 255, and for every `Material` variant.
  - **Water marks:** surfaces rebuilt from the column marks equal a whole rebuild after water and
    solidity changes, including at the x wrap and the z wrap on a torus.
- **Done check:**
  - the cubarium-gpu GPU suite and the new tests pass on the 5090 (labd);
  - a labd job builds the scatter, list and roof pipelines on eidolon's 3070 and records whether
    they compile, with the fallback noted if not;
  - a timestamp of a 100,000-record and a 4 Mi-record scatter, reported.

### RF1-FEED: fields at the sim, lanes at the pack (packets still bricks)

- **Interface:**
  - new `crates/cubarium/src/sink/gpu/feed.rs`:
    - `FieldDelta`;
    - `FieldFeed::{new(pool), reset_from(&VoxelView) -> FieldLanes, fill(&VoxelView, &mut
      FieldDelta), reset()}`;
    - `FieldLanes::{apply(&FieldDelta, mark), water(i), pore(i)}`;
  - `PackSnapshot.fields`;
  - `SnapshotCopier::fill_scene` (parallel parts, plus the P-09 fix);
  - `texel_of_bytes`, and `Fields { View(&VoxelView), Lanes(&FieldLanes) }` read by `overlay`,
    `fill_full` and `fill_delta`;
  - `Hint.fields`;
  - `split_pack_side(generation, lanes)`;
  - `Packer::bake_sky_on(gpu)`;
  - `PackOracle::through_feed()`;
  - `pack_oracle --feed --gpu-sky`;
  - per-source `#dirty` counters and a larger `PackLaps::ROOM`.
- **Files:** SN, `feed.rs` (new), HO (only `LiveHook`, HO:3066-3170, and `PackLaps::ROOM`,
  HO:775), SV, PR (only `PackSide`, `prepare` and `split_pack_side`), OR,
  `crates/cubarium/examples/pack_oracle.rs`.
- **Lane:** `renderer-worker` (Opus, high).
- **Test pass** (`test-author`):
  - **Quantise-then-pack:** `texel_of_bytes(water_byte(f), pore_byte(p))` equals `texel_of(f, p)`
    for every material, including built ones; for `f` at and around `WATER_EPSILON`; and for `p`
    that is negative, NaN, above 1 or on a quantum boundary.
  - **Shadows:** after any sequence of sim ticks and posts, the producer's shadows equal a fresh
    quantisation of the live world. Cases: a sparse journal, a dense one, one whose history
    expired (`None`), a new world, a dig that relays soil, a saturated-zone move (`mark_all`), and
    the overlapped tick's lend and restore.
  - **Records:** each delta holds a cell at most once, and only cells whose byte moved.
  - **Lanes:** the pack's lanes equal the producer's shadows after every applied snapshot. A
    snapshot taken in twice changes nothing. A stale generation never reaches the next world's
    lanes.
  - **Whole picture:** the change-only pack through the feed equals the full pack of the live
    world every tick, on small worlds with showers, digs, builds, plant steps and torus seams, and
    at 10× speed (many ticks a post).
  - **The fixed path:** `Stager` and `pack_beside` stay byte-identical (view mode).
- **Done check:**
  - the cubarium CPU suite and the cubarium-voxel suite pass;
  - `pack_oracle --feed` passes on the small saves and on World 5, with `--gpu-sky`, as one labd
    job on the 5090;
  - B1.

### RF1-LIST: lists through the hand-over and presenter

- **Interface:**
  - `Prepared` texels become `List | Whole`;
  - `absorb` merges sorted lists;
  - `LIST_CAP` = 2²² records, and `publish_with` goes whole past it;
  - the hosted `fill_with` emits `changed` cells with `master` texels;
  - roof planes are not sent in list packets when the presenter derives the roof (treated as
    presenter-owned, as glyphs are at PR:1152);
  - `adopt` applies the list to the twin and builds `FeedDerive`;
  - the flip calls `record_feed`, and withheld frames take the union of their derives;
  - a doc-hidden `Prepared::list_mut()` for the oracle's mutation check;
  - stats keys in HO and in `crates/cubarium-godot/src/renderer.rs`.
- **Files:** PR, SV (`fill_with` only), FC, HO (`pack_snapshot` and stats),
  `crates/cubarium-godot/src/renderer.rs`.
- **Lane:** `renderer-worker` (Opus, high). This is concurrency work: the hand-over and the
  front/pending flip.
- **Test pass** (`test-author`):
  - **Hand-over:** for any order of publishes, takes, skips and give-backs, the twin after each
    adoption equals the pack's `master` at that `seq`.
  - **The cap:** a merged list past the cap arrives whole, and the picture is unchanged.
  - **One version a frame:** a frame never shows texels of one version with the meshes or classes
    of another.
  - **Withheld frames:** they lead to no whole rebuild, and the next drawn frame's hierarchy
    equals a whole rebuild.
  - **Generation:** a reset drops lists of the old generation.
  - **GPU image:** after N adoptions on a small world it equals the twin.
  - **Roof:** with no roof plane sent, the GPU roof still equals `roof_table` after digs.
- **Done check:** the cubarium GPU suite passes, RF1-PROOF's oracle passes on its branch (small
  worlds and World 5), and B2.

### RF1-PROOF: the GPU oracle and the bench keys

- **Interface:** `FeedOracle` (OR) and `crates/cubarium/examples/feed_oracle.rs` (§6.2);
  `scripts/render-bench/driver.py` and `test_summary.py` read the new keys (§7).
- **Files:** only those, plus OR.
- **Lane:** Codex (xhigh). The oracle is fully specified here, and a model other than the
  implementers' keeps it independent.
- **Test pass:** the oracle is the test. Its own checks:
  - the mutation run fails;
  - a run that skips the scatter on one version fails;
  - a clean small-world run passes.
- **Done check:**
  - those three checks;
  - the World 5 run completes in minutes with the GPU sky bake (labd, 5090);
  - `test_summary.py` passes.

---

## 9. Risks and open questions (plan item 8)

### 9.1 Wrysk's

Nothing in stage 1 is meant to show on screen, and none of these blocks it.
- **May come up: slower ground marks and vines.** If B2 shows the session thread limiting sim
  ticks, ground marks and vine draws could refresh at 2–5 Hz instead of every world version. That
  would cut the grounds and covers copy (3.5–3.8 ms each a post, measured) until stage 4's flora
  version marks arrive. They would update visibly later than the world does, so it is Wrysk's call.
  Not proposed now.
- **May come up: what follows stage 1.** Stage 3 (instances) removes the plant bursts and most of
  the remaining compose. It risks plant visual parity, so its order against stage 4 is Wrysk's
  to set when stage 1 lands.

### 9.2 Engineering, resolved by this plan

| Risk | Resolution |
|---|---|
| The overlay compose stays: the gain is smaller than the note's S1 suggests (§3, §7) | Per-source counters in RF1-FEED. Overlay tightening stays out of scope (Wrysk: CPU-pack tuning stops). Stage 3 removes the cause |
| §9's counts came from an unconfigured `Packer` with animals stamped (§1.3) | Sizes use them as an upper bound. RF1-LIST records the app's real list sizes |
| A missed journal mark gives a stale picture | `FreeWater` already refuses an unjournalled write at compile time (WJ:502-586). The soil marks layers on bucket writes (SO:443-450), whole columns on relayout (SO:989), and everything on a saturated-zone move (SO:884, 931). Both oracles hold lanes to the live world each tick |
| Lanes and shadows drift apart (a snapshot dropped or applied twice) | One-slot lane, an `applied` flag, a debug sample assertion, the oracles |
| `texel_of_bytes` differs from `texel_of` | Property test (RF1-FEED) |
| STORAGE_BINDING on the 256 MiB volume changes its layout or compression and slows the primary pass | Only hosted renderers set it. B2 compares the per-pass GPU means with B0. Fallback if it regresses: scatter into a small storage atlas and copy the touched bricks texture to texture |
| R8Uint storage, or CORE-3070 on eidolon | Checked at device creation; compile test on eidolon in RF1-GPU. Fallback: today's CPU roof and brick path, kept in the code |
| A giant list stalls a flip | `LIST_CAP` sends it whole, as the quarter rule does now |
| The session thread gets more posts | The post shrinks from 15–36 ms to about 4–8 (estimate) with its parts parallel. B1 checks sim ticks/s |
| `PackLaps` silently drops new counter names | `ROOM` raised in RF1-FEED |
| Device loss | The twin stays, so recovery stays possible. Its wiring is a separate follow-up; none exists today |

**Three biggest risks:**
1. **The modest gain.** Overlay compose remains, and the split of its dirty cells is unmeasured.
2. **Stale pictures** from a missed mark or drifting lanes. Only the whole-image oracles catch
   them.
3. **GPU portability and cost.** Storage writes into the volume, R8Uint storage, and the 3070
   compiler.

### 9.3 What of Astra's staged plan still stands

- **Done already.**
  - Step 1, preparation separated from drawing: RB-UNTANGLE.
  - Step 2's feed opt-out: RB-FEED.
- **Replaced by this plan.**
  - Step 2's typed water and soil publication becomes the per-cell field lists.
  - Her "dense tiles" fallback becomes the whole compare and `LIST_CAP`.
  - Her R16 water and soil-run encodings aren't adopted: the measured counts make per-cell display
    bytes enough (note §9).
- **Still standing.**
  - Design part 2, journals at write sites: stage 1 depends on it.
  - Part 3, immutable packets, independent cursors, never a wrong base: unchanged here.
  - Step 3, instances: stage 3.
  - Step 4 and part 5, bounding GPU work, the 4K budget and GPU derivation: this plan does the
    hierarchy and the roof; sky, canopy and glow go to stage 4; the 4K measure (P-39) stays open.
  - Her budget table: per-frame update work stays inside her 2–4 ms (estimate, §4.2).
