---
design_status: proposal
last_reviewed: 2026-11-01
---

# RENDER-FEED: the plan for the GPU-resident world, in one push

Plan for Wrysk and for the implementers, written 2026-10-31 for 2026-11-01. It replaces the
stage 1 plan (`/home/wrysk/wryskware/cubarium/design/render-feed-1-plan-2026-11-01.md`) and cites
its sections where they still hold. Nothing was built or run for it. "Measured" always cites a
run; every other number is an estimate and says so.

**Wrysk's direction** (2026-10-31, `design/renderer-look.md`, "The renderer's architecture",
"Renderer and app look", last bullet): the GPU-resident world fed by change lists ("yeah lets do
it"), reached without in-between steps: "idk id say not waste effort on inbetween steps. its not
going to take that long and im not really that worried about the look. on the past youve stalled
on 'correctness' when visually theres no perceptible difference. i dont want to be in the same
loop. pixel identical is not a requirement". Plants and animals go to the GPU in the same push. A
render change is judged by what is visible: captures and the bench. Exact pack oracles are
diagnostics, never merge gates.

**Scope.** The research note's stages S1 to S4 as one target
(`/home/wrysk/wryskware/cubarium/design/7_Research/render-feed-2026-11-01.md`, §6): terrain lanes
resident on the GPU and fed by on-screen change lists, plants drawn as GPU instances, animals as
figures, and the derived planes built on the GPU. The app keeps no CPU overlay compose at any
merge. S5 (GPU water) and S6 (GPU meshing) stay out.

---

## Summary (one screen)

**The end state.**
1. **The GPU holds the world.** Three byte lanes per cell (material, water, pore) and a mark
   lane live in GPU buffers. One kernel writes the change lists into them. A compose kernel
   rebuilds the texels of the bricks that changed, from the lanes, the marks and the plant
   cells, into the volume every draw pass already reads. A rolling scrub recomposes every
   brick about twice a second, so a missed change heals by itself.
2. **Plants are instances.** Each stand is one record with a stable slot: its shape (model,
   step, variant), turn, foliage fills, colour state with its fade, and wind. A GPU kernel
   voxelises the records with the CPU's own stamping rule, ported: turn, thinning hash, height
   bands. Its output feeds the plant pass and the volume. Colours come from a GPU table indexed
   by the existing colour key, so the 256-slot style table no longer serves plants.
3. **Animals stay figures.** The figure track is unchanged. Carcasses travel as mark records.
   Specimens stay a tool feature of the CPU path.
4. **The planes are built on the GPU.** Canopy and glow get new kernels. The roof and the
   brick hierarchy are rebuilt from lists. The sky keeps its GPU bake, now reading the
   resident terrain and writing the resident plane with no read-back. The emitter table is
   built on the GPU.
5. **What the CPU sends and no longer does.** Each version, the session thread posts the water
   and pore changes (stage 1's producer). The pack thread becomes an encoder: it sends material
   edits, changed stands as records, changed marks, figure poses and terrain-only meshes. Gone
   from the app: the compose, `master` and its twin, the plant style stamping, the plant list
   renumbering, the water and soil snapshot copies, the Mirror, the CPU canopy, glow and sky
   read-back, and brick packets.

**Packages.** RF-WORLD, RF-LIFE, RF-ENCODE and RF-PROOF run in parallel and write no file in
common. RF-SWITCH follows them: it wires the pieces and switches the app over in one merge.

| # | Package | Lane | Done when |
|---|---|---|---|
| 1 | **RF-WORLD**: lanes, scatter, compose, scrub, roof, hierarchy, resident sky (cubarium-gpu) | `renderer-worker` (Opus, high) | its GPU tests pass; it compiles on eidolon |
| 2 | **RF-LIFE**: shapes, colour table, instance expansion, plant pass, canopy, glow, emit table (cubarium-gpu) | `renderer-worker` (Opus, high) | its GPU tests pass; a forest still matches main's by eye |
| 3 | **RF-ENCODE**: field producer, encoder, packet lists and merge (crates/cubarium) | `renderer-worker` (Opus, high) | its CPU tests pass; the World 5 encode timing is in |
| 4 | **RF-PROOF**: side-by-side capture tool, bench keys, diagnostic texel diff | Codex (xhigh) | it runs on main against itself |
| 5 | **RF-SWITCH**: wiring, app switch, deletions | `renderer-worker` (Opus, high) | captures and the bench, looked at |

Independent tests: one Codex (xhigh) pass per build package, from §9's behaviours.

**Expected bench** (World 5, estimates; basis in §8):
- world versions: about 10 / 15 / 10.5 / 3 a second (dry still / dry orbit / downpour / flood),
  against 4.25 / 3.50 / 5.52 / 2.98 measured. That is the sim's tick rate.
- encoder p50: about 35–50 ms, against a pack p50 of 137–197 ms;
- encoder max: about 80–150 ms on a plant step, against 724–961 ms;
- session post: about 5–9 ms, against 29–36 ms;
- sim ticks: up about 5–15 %;
- camera fps: unchanged;
- RAM: 1.5–2 GiB less. VRAM: about 0.35 GiB more.

**Wrysk's questions.** None blocks the push. Three may come up if the captures show a
difference (§10.1): plants under water, plant shadows on terrain under the hardware sun, and the
outline where two stands' crowns meet.

**Three biggest risks.**
1. **Plants read differently.** The stamp, thinning, bands, fades, canopy and glow are ported to
   WGSL. Captures decide.
2. **A stale texel** from a missed dirty brick. The scrub heals it within about half a second
   and counts what it fixed.
3. **GPU cost and portability.** The lanes take 512 MiB of storage buffers. The march takes over
   plant shadows from the RTX stop geometry. eidolon's 3070 compiler may fault (CORE-3070). The
   4K budget is unmeasured (P-39).

---

## 0. Sources and line numbers

- **Stage 1 plan citations.** Code citations taken from the stage 1 plan (its §0 table of tags
  HO, PR, SV, SN, OR, FC, LT, GV, RV, UP, RC, MC, WA, WB, BR, WJ, SO, WO, WH) hold on main.
  The exception is OR: `oracle.rs` changed in `bc32108d`.
- **New citations** were checked at main `bc32108d` for this plan.
- **Read for this plan:**
  - the stage 1 plan;
  - the research note's §4, §6 and §9;
  - the render audit
    (`/tmp/claude-1000/-home-wrysk-wryskware-cubarium/56f0ddde-1404-4e20-9b6c-1aba0e4e77ad/scratchpad/render-audit/cubarium-render-audit.html`,
    its text, and the maps in that scratchpad's `audit/` folder). Problem numbers P-nn are its
    register;
  - `design/renderer-look.md`, "The renderer's architecture".

New tags:

| Tag | Absolute path |
|---|---|
| ST | `/home/wrysk/wryskware/cubarium/crates/cubarium/src/voxel/stand.rs` |
| MO | `/home/wrysk/wryskware/cubarium/crates/cubarium/src/voxel/model.rs` |
| AN | `/home/wrysk/wryskware/cubarium/crates/cubarium/src/voxel/animal.rs` |
| PT | `/home/wrysk/wryskware/cubarium/crates/cubarium/src/sink/gpu/plants.rs` (`PlantTracker`) |
| PA | `/home/wrysk/wryskware/cubarium/crates/cubarium/src/sink/gpu/palette.rs` |
| GP | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/plants.rs` |
| GE | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend/geometry.rs` |
| LI | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend/render_core/life.rs` |
| ME | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend/mesh_core/mesher.rs` |
| RT | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend/mesh_core/rtx.rs` |
| SB | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/src/wgpu_backend/sky_bake.rs` |
| WW | `/home/wrysk/wryskware/cubarium/crates/cubarium-gpu/shaders/world.wgsl` |

---

## 1. The end state (plan item 1)

### 1.1 What lives on the GPU

All of it belongs to the presenter. Sizes are for World 5 (512 × 256 × 512, N = 67,108,864
cells, 131,072 bricks of 8³).

| Resource | Size | Written by | Read by |
|---|---|---|---|
| **Terrain lane**: one u32 a cell, `material | water << 8 | pore << 16` | 256 MiB | scatter of material, water and pore records | compose, sky bake, glow air counts, roof |
| **Mark lane**: one u32 a cell, the mark word (§2.6) or 0 | 256 MiB | scatter of mark records | compose |
| **Volume** (`world[0]`, `Rgba8Uint`, today's format, GV:716-725) | 256 MiB | compose only | every draw pass, unchanged |
| **Instances**: one record a stand slot (§5.2) | about 20 MiB (150,000 × 128 B) | upserts | expansion, canopy, glow, picks |
| **Shape library**: every model step and variant's cells, plus procedural glyph shapes | < 4 MiB | at load; new procedural shapes on first use | expansion |
| **Colour table**: one row per `ModelKey` index (ST:510-557; `COUNT` 518,400) | about 8 MiB | rows filled on first use | plant pass, emitters |
| **Life cells**: expanded plant cells, also binned by brick (§5.3) | about 64 MiB for 2 M cells (World 5's count is unmeasured, §9 RF-LIFE) | expansion | plant pass, compose, emit table |
| **Canopy plane** (today's texture and format) | 4 MiB | canopy kernel | the shaders' `canopyAt`; plant bytes |
| **Glow volume** (today's 128 × 64 × 128 RGBA8, `GLOW_CELL` 4, GV:1212) | 4 MiB, plus scratch | glow kernel | shaders, unchanged |
| **Roof plane** (R8Uint) | 64 MiB | roof kernel on listed columns | shaders, unchanged |
| **Sky plane**, plus a back plane while a whole bake runs | 64 + 64 MiB | sky bake | shaders, unchanged |
| **Emitter table** (`EmitCell` layout, GV:87-108; `EMIT_TABLE`, GV:71) | 0.5 MiB | emit kernel, each frame | `cellEntry` (WW:567-580), unchanged |
| **Brick hierarchy** (l1, l2), water surfaces | as today | list-driven patch (stage 1 §4.4) | as today |
| **Dirty-brick bits** | 16 KiB | scatter, expansion, scrub | compose |

**Gone from VRAM:** the back image (256 MiB). Whole loads write the lanes, not the volume. The
staging store's brick payloads go too.

### 1.2 What the CPU sends each version

**From the session thread's post** (stage 1 §2, unchanged): `FieldDelta`, water and pore
records as `(cell, byte)`, from the producer's shadows on the sim's pool. The flora and fauna
scene parts are copied in parallel tasks (stage 1 §2.2, item 3). Terrain stays an `Arc` share
with the P-09 fix (stage 1 §2.4).

**From the encoder** (the pack thread, renamed by role; the thread stays):

| Item | Source | Size, typical |
|---|---|---|
| **Material records**, `(cell, Material code)` | the terrain edit log (`terrain_changes_since`) | 0 without edits; a dig: hundreds |
| **Field records**, passed through | the snapshot's `FieldDelta` | 550–580 water and 1,100–1,800 pore (measured, note §9) |
| **Instance upserts and removals** | stands whose drawn inputs moved (the existing value compare, ST:1211-1231) | 6–58 stands a tick (measured); all of them, about 150,000, on a plant step |
| **New colour rows and new procedural shapes** | first use only | bytes |
| **Mark records**, `(cell, mark word)` | ground marks, vines and carcasses, diffed against the encoder's shadow (§2.6) | hundreds |
| **Vine fades and mark emitters** | `VineFades`, emitting marks | tens |
| **Figure poses** | as today (PR:1484-1493) | about 70 KB |
| **Terrain-only chunk meshes and classes, the pick map** | `MeshPrep` from material and marks (§2.4) | on digs and mark changes only |
| **Boxes for the derives** | from the material records | on edits |
| Weather, column tops, curve gains, stats | as today | — |

### 1.3 What the CPU no longer computes

| Today | End state |
|---|---|
| Overlay compose, `fill_delta` and `fill_full` in the app (SV:3439-4322): 36–88 ms p50 | the GPU compose kernel (§4.2) |
| `Delta.master` (256 MiB) and the presenter's twin (256 MiB) | gone. Classes come from material and marks; derive sets from the lists |
| The style table's stamping of plants: `Palette` slots per texel, `model_style` into `styles` (ST:1429-1459, PA) | the GPU colour table keyed by `ModelKey::index`. `Palette` serves marks only |
| `PlantTracker` gather, renumbering and list build (PT; P-05, P-06): 9–16 ms a pack, 0.6–1 s bursts | GPU expansion from stable slots |
| `stamp_model` (ST:1276-1423) for plants | ported to the expansion kernel |
| `SnapshotCopier` water, pore and soil copies, `Mirror`, `wet_bits` scan (P-08, P-10) | stage 1's producer and the GPU lanes |
| CPU `Canopy`, `Glow`/`GlowSet` and glow ease (LT:923-1830) | GPU kernels |
| Sky bake read-back and whole planes in packets (P-03) | the plane stays resident; dig cones re-bake on the GPU |
| Roof table and roof planes in packets | the roof kernel |
| Per-frame CPU emitter table (`emit_cells`, SV:3267) | the GPU emit kernel |
| Brick packets, `write_upload`, the ¼ whole conversion, the 8-frame volume slicing | lists and lane slicing |

**Kept on the encoder** until the other session's flora version marks exist:
- the stand value compare (6.6–6.9 + 2.9–3.0 ms);
- ground marks (8.2–10.3 ms);
- the vine key (5.4–6.4 ms);
- the terrain lap, `Effects::observe` (7.4–9.7 ms);
- meshes on digs (1.3–1.5 ms).

These are the RB-PACK phase medians (audit §7). The research note's S4 names the flora marks as
their fix.

### 1.4 What still holds from the stage 1 plan

- **§2, the producer, entire.** Its `FieldLanes` on the pack side are dropped: the encoder
  passes the records through, and the GPU holds the lanes.
- **§2.5's survivors:** the `PackLane`, versions and base checks, generations, back-pressure, and
  bounded memory.
- **§4.3, the upload path.** The list travels through the `UploadRing` with `Upload::buffer`.
  One version, one flip.
- **§4.4's derive kernels:** `level1_list` and `level2_list`, `rcore_roof.wgsl`, the water
  `mark_tiles`, and sky-cut. Their inputs change (§4.4 here).
- **§4.5, the hand-over with lists,** extended to several list kinds, each merged by its key
  (§5.4).
- **§4.7, portability.**

---

## 2. Plants as instances (plan item 2)

### 2.1 Today, in one paragraph

**Stamping.** The app runs with `[figures] plants = "models"`, the default
(`crates/cubarium/src/voxel/figure.rs:241-253`). `Stands` stamps every stand's model cells into
the texels (ST:1276-1423, through `each_plant_cell`, MO:980-1013).

**Drawing.** The plant pass then draws every dry plant cell as a swaying, growing cube from the
plant list (PT:1-21; `pack_cell`, GP:183-198), capped at `MAX_PLANT_CELLS` = 2¹⁸ (GP:3; the
excess is dropped, GE:928-936). The walk lets its ray through dry plant cells, but they stay in
the volume for the sun march, the sky plane, the canopy and AO (WW:148-153). They are also meshed
as glyph faces into the chunk meshes and listed as RTX stop geometry (ME:14-21, ME:43-68; RT:13-18).

**Colours.** A cell's colour is a style slot (`a` byte, 256 slots, GV:66) that the `Palette`
reference-counts per texel (PA:1-10). The slot holds the colour of a `ModelKey`: species, cell
class, model material, height band, wilt, heart, ripe, lip and cured (ST:510-557).

### 2.2 The instance record

One record per stand, in a slot that is stable for the stand's life. The encoder keeps
`slot_of: FxHashMap<u64, u32>` and a free list. A slot is freed only after the stand's leaving
cells have faded (§2.5).

| Field | From (today's code that computes it) |
|---|---|
| `slot`; stand id (two u32, for the thinning hash) | the encoder's slot table |
| anchor cell, quarter turn | `drawn_site` (ST:566-588), `plant_quarter` (ST:713-715) |
| species; shape id (model, step, variant, or a procedural glyph shape keyed by trunk height and crown radius) | `model_inputs` (ST:1137-1183), `pick_sized` (MO:204), `as_drawn` (ST:616-626) |
| foliage fill per layer (≤ `MAX_FOLIAGE_LAYERS` = 4) | `ModelInputs.foliage` |
| colour state: wilt, ripe, fruit and crop, lip, cured | `ModelInputs` (ST:471-488) |
| emission: candle curve, emits-whole | `Stands::emission`, `candle_class` (SV:3520-3535) |
| **previous** shape, fills and colour state, and `t0` (frame-clock seconds, from the list's epoch) | the encoder's last sent record |
| wind: `x`, `amp`, `lag` (`PlantRec`, GP:155-159) | `PlantConfig` (PT) |
| canopy discs, one per foliage layer: column, reach, r², drawn cell, transmission | `Canopy`'s `Disc` (LT:890-899), rounded by `TRANSMISSION_STEP` |
| flags: alive, leaving, settled (a clock jump draws as it stands) | the encoder |

**Sizes (estimate).** About 128 B a record, so the whole table is about 19 MB. A plant step
(about 150,000 records) is one 19 MB upload, through the ring in 32 MiB frame slices.

### 2.3 How the GPU voxelises it

**The expansion kernel** (`life_expand.wgsl`, RF-LIFE) runs when any record changed. It
re-expands every live instance; that is simpler than allocating per-instance ranges.

**Passes:**
1. count;
2. exclusive scan;
3. write.

**Each instance's cells follow `each_plant_cell` (MO:980-1013) and `stamp_model`'s per-cell
rules, ported:**
- turn by the quarter about the anchor;
- wrap x, and z on a torus;
- clip y;
- thin a foliage or drape cell by `keeps(stand_id, offset, layer, fill)` (MO:798);
- band by `colours::band` of the unturned height;
- fallen cells as top-band foliage, the fruit plate band, and accents shown by ripeness;
- the cell kind (trunk, crown, heart) and the `ModelKey` index.

**Hash.** Port `keeps` exactly if its 64-bit hash is cheap to emulate in u32 pairs. A different
32-bit hash is acceptable: it changes which cells thin, not how many.

**Cells in solid terrain.** `each_plant_cell` drops them (MO:1009-1011). The GPU does not:
- the compose ignores life in solid cells;
- the plant pass discards a cell whose volume texel is solid.

So a dig next to a tree needs no re-expansion.

**Outputs:**
- **The plant pass's cell list** in today's `pack_cell` words (GP:183-198). Each cell carries:
  - the instance slot in the plant field (19 bits, as today);
  - its weight in the plant's height;
  - arriving or leaving, with its start time from the shape's grow rank (`GrowOrder`: root up
    or axis out) mixed with the `jitter` hash, as PT:13-20 describes;
  - its face weights for drape cords.

  The draw is indirect, with the count from the scan. The `MAX_PLANT_CELLS` cap goes: buffers
  grow to the count.
- **Life cells binned by brick** for the compose (§5.3). Each cell carries:
  - its life bytes: part, glyph and emissive bits in `r`, and the plant byte in `b` (§2.4);
  - a priority, and the slot.

  Crown edges come from the instance's own cell set. A crown cell whose x neighbour is not a
  kept crown cell of the same instance gets an edge.
- **Crown counts per column**, for the pass nibble (`count_crowns`, LT:1248).
- **Emitters**: emissive cells with their curve and their colour row.
- **Dirty bricks**: the bricks of every changed instance's old and new bounding box.

**Cost (estimate).** About 2 M cells re-expanded, at 0.3–1 ms on the 5080, only on versions where
a stand changed. A full plant step adds the compose of every plant brick, 30,000–60,000 bricks:
a few ms, spread over frames by the compose budget (§4.5).

### 2.4 How it is drawn

**The plant pass draws every plant cell, wet or dry.**
- Under a new specialisation constant, `FEED_LIFE`, the walk passes every plant cell. Today it
  passes only dry ones (WW:148-153). A submerged plant is then drawn by the plant pass, under
  the water layer, rather than by the walk (§10.1).
- **Colour** comes from the colour table: the row of the cell's `ModelKey` index. During a fade
  it is mixed between the previous and the current state's rows (§2.5). It no longer comes
  from a style slot.
- **The pass's shading is unchanged:** supersampled visibility, shade, and the RTX plant sun
  (LI:326-399).
- `fine.rs`'s tips (`tips_into`, GP:256-275) come from the instance wind fields.

**Plants leave the chunk meshes.** The encoder's `MeshPrep` classes come from:
- material (`TERRAIN`);
- mark words (`GLYPH`/`STOP` for logs, sprouts and carcass boxes, the `class_of` rules at
  ME:58-68).

They no longer come from texels. A growing plant therefore never remeshes terrain (the note's S3).

**Plant shadows on terrain under the hardware sun.**
- Today they come from the stop geometry in the chunk meshes (RT:13-18).
- The app's look switches from `SunPath::Hardware` to the existing
  `MeshSun::HardwarePlantMarch` (RT:20-22, 55). That is the terrain by RTX, then the march over
  bricks that hold sun-stopping parts. The compose still writes those parts and the hierarchy's
  sun-stop bits.
- Its cost is not in any summary I found: RF-SWITCH's bench measures it.
- Fallback, if it costs too much: a box BLAS per shape and TLAS instances per stand (the note's
  S3).

**AO, the sun march and the plant byte.**
- The volume keeps each plant cell's part bits, so AO, the sun march and the sky see plants
  as today.
- The plant byte `b` (LT:1305-1330) is computed per life cell after the canopy kernel:
  - the low nibble is the column's transmission above the cell, divided by the instance's own
    discs;
  - the high nibble is the crown pass chance from the column's crown count.
- A canopy change dirties the bricks of the columns it moved, so the plant bytes there are
  recomposed.

**Picks.** The plant pass writes the slot into the frame's pick probe. The presenter maps slot
to stand id from the slot table carried in the packets. This fixes P-20 for plants.

### 2.5 Style slots, ghosts, colour fades, grow-in and wind

- **Style slots.** Plants stop using them. The colour table has one row per `ModelKey` index
  and never runs out (P-27 ends).
  - **Filling rows.** The encoder fills a row the first time an instance needs that key. It
    reuses the colour code `model_style` calls today (ST:1429-1459).
  - **What a row holds:** the cell colour, the emission, the texture role and the face slots.
  - The 256-slot `Palette` stays for marks only: litter, carrion, logs, film, sprouts and
    carcasses, a few dozen styles.
- **Colour fades** ("Nothing pops": every plant colour, tone or glow change eases on the frame
  clock).
  - A record's colour state change keeps the previous state and sets `t0`. The shader mixes the
    two rows by the same ease over `FOLIAGE_FADE_S` (ST:449).
  - Emission eases the same way, and the glow kernel injects the eased colour. That replaces
    the CPU fade clocks and GLOW-EASE holds (`ease_holds`, SV:3483-3488).
- **Grow-in and ghosts.**
  - A cell in the new shape and not the old one arrives; a cell in the old and not the new
    leaves, timed by rank as today (PT:13-20).
  - A leaving cell is drawn by the plant pass from the previous state. It stays in the volume
    with its CELL-SHRINK size (`plantSize`, WW:621-628) until it has shrunk. It is composed
    only in dry air with no vine, as `overlay` does today (SV:3489-3501).
  - **Expiry.** Once the fade window has passed, the encoder sends a settled record (previous
    := current), which dirties its bricks. A dead stand is sent as leaving, then removed.
  - The CPU ghost table and `PlantTracker` go.
- **Wind.** The `Breeze` uniform is unchanged (GP:23-127). Each instance carries `x`, `amp` and
  `lag`; each cell's weight comes from its height in the shape (`PlantConfig::weight`).

### 2.6 Marks, vines and carcasses: CPU-encoded mark words

**Why marks stay on the CPU.** Ground marks (sprout, log, litter, carrion, film), latticevine
cells and carcass boxes depend on:
- ground records;
- cover draws;
- support searches (`stamp_carcasses` follows the ground ±3 rows, AN:1844-1926).

The encoder keeps computing them, with `Stands`' mark-only passes and `place_vines` /
`place_film` (ST:1082-1134, 1465-1496), until flora version marks exist. It keeps a shadow
(cell → word) and sends only the changed cells.

**The mark word** (u32): the life bytes today's composer gives the cell, plus flags:
- `r` bits 2–7: part and glyph;
- `b`;
- `a`: the `Palette` slot, or the vine tile byte (WW:604-613);
- *present*;
- *over plants*: carcasses (an animal stamp beats a plant in its cell today, SV:3451-3468);
- *b from canopy*: a part whose plant byte the canopy sets.

---

## 3. Animals (plan item 3)

- **Living animals.** They stay figures (`AnimalDraw::Models`, the default). The figure track
  is unchanged:
  - pose records ride every packet (PR adopt, `put_figure_models`, `track.push`);
  - `FigureTrack` keeps its two newest ticks.

  With world versions near the tick rate, the track gets a pose every tick. P-21 (the frame
  clock running past the newest tick) is checked in the orbit MP4 (§7). If figures overshoot,
  the fix is the clock cap (HO:866-873), engineering, not a look call.
- **Carcasses** become mark records with the *over plants* flag: today's darkened lying box, or
  the remains glyph, computed by `stamp_carcasses` (AN:1848). A carcass box is a `GLYPH`/`STOP`
  class cell, so it keeps its chunk-mesh faces and its RTX stop geometry. It reads as today.
- **Specimens** (`stamp_specimens`, AN:1932) are unsimulated animals for `voxel_specimens`'s
  strip, a tool. Tools keep the CPU pack path (§6). If the app ever needs them, they travel as
  carcasses do.
- **Sleep and idle pose marks** (`pose_at`, SV:3467-3477) exist only for stamped living animals.
  The app doesn't stamp them, and the feed path supports figures only.

---

## 4. The GPU world and the derived planes (plan item 4)

### 4.1 Lanes and the scatter

`feed_scatter.wgsl` (RF-WORLD):
- one invocation per record;
- workgroup 256, with a second grid dimension past 65,535 groups (stage 1 §4.2).

Material, water and pore records each write their byte of the cell's terrain word with
`atomicAnd` then `atomicOr`. Neighbouring cells share no word, but lanes of one cell do. Mark
records store the whole word. Each record ORs its brick's dirty bit.

The terrain and mark lanes are plain storage buffers (core WGSL, no special texture formats).
At 256 MiB each they bind above WebGPU's 128 MiB default; the device already asks for the
adapter's limits (WB:399-400, note §6). The volume needs no `STORAGE_BINDING` read access: the
compose only writes it.

### 4.2 The compose

`feed_compose.wgsl` (RF-WORLD) takes one workgroup of 512 per dirty brick, one invocation per
cell.
1. Read the cell's terrain word and mark word.
2. In workgroup memory, resolve the brick's life cells (§5.3) per cell. The winner is the
   lowest `(priority, slot, cell order)`.
3. Write the texel. In priority order:
   - **solid:** the terrain texel from material, water and pore (`texel_of_bytes`, ported:
     SV:4274-4322, built kinds in `a` as `VoxelTexel::pack_built`);
   - **air, a mark with *over plants*;**
   - **air, a live plant cell;**
   - **air, a leaving plant cell, only when dry and with no vine** (SV:3489-3501);
   - **air, a mark;**
   - **air, plain:** `g` = water.

   Plant cells write `a` = 0. Once the plant pass draws them all, no shader should read a
   plant cell's style; RF-LIFE checks every `styleTex` read that can meet a plant cell under
   `FEED_LIFE` and routes it to the colour table.
4. Append the brick's 4³ blocks to the hierarchy list. Append the brick's columns to the roof
   list when a material record touched it.

**Cost (estimate).** A typical version dirties 1,000–3,000 bricks: about 0.5–1.5 M cells at
0.05–0.2 ms.

### 4.3 The rolling scrub

Each frame a scrub pass takes the next `SCRUB` bricks round-robin. The default is 4,096, so it
laps the world's 131,072 bricks in 32 frames, about half a second. Its cost is about
0.05–0.1 ms a frame (estimate).

- **What it does.** It computes each brick's texels as the compose would, with the volume bound
  read-only, and compares them with the volume.
- **On a difference.** It sets the brick's dirty bit and adds the count of differing texels to
  `scrub_fixed_texels`. The compose that follows rewrites the brick.

**Its role:**
- **Correctness by construction.** Any missed dirty mark heals within half a second.
- **A diagnostic.** A count that stays above 0 names a missed mark to fix. It is not a gate.

### 4.4 The derived planes on the GPU

| Plane | Kernel | Reuses | When it runs | Cost (estimate) |
|---|---|---|---|---|
| **Brick hierarchy** | `level1_list` / `level2_list` over the compose's block list | `rcore_bricks.wgsl`, new entry points (stage 1 §4.4 item 1). No region cap: the P-23 whole rebuilds go | each composed brick | µs |
| **Roof** | `rcore_roof.wgsl`, columns top-down (stage 1 §4.4 item 2); columns = those of material records | new kernel, `roof_table`'s rule (SV:4332) | on edits | µs |
| **Water surfaces** | `WaterLayer::mark_tiles` (WA:974), one-column `TileBox` per column of water and material records | existing | each version | as today |
| **Sky** | `sky_bake.wgsl` reading the terrain lane instead of an uploaded solid bit set (SB:243-262), writing the resident plane. Whole bake into the back plane in per-frame dispatches bounded by `cell_steps` (SKY-BAKE-BOUND, SB:9-19), then a swap. Dig cones re-bake from `LocalSky::plan` (LT:296-408) as a region dispatch into the live plane | existing kernel and fan tables (`FanSteps`, LT:147) | load; digs | whole 10–20 s of GPU time at World 5, spread over frames (note §4); a dig cone tens of ms, spread |
| **Canopy** | `canopy_build.wgsl`: each instance's discs scatter `(cell, transmission)` into their columns; per column keep the `CANOPY_STEPS` = 4 strongest steps, highest first, with running products (LT:907-922's rule, ordered by `(cell, slot)`) | new kernel; the plane format and `canopyAt` unchanged | whole rebuild whenever any disc changed | 0.3–1 ms (note §4) |
| **Glow** | `glow_build.wgsl`: air counts per glow cell from the terrain lane, refreshed for dirty bricks. Emitters inject their eased colour × curve gain. A windowed relaxation per source over `reach` steps, falling off linearly, with terrain stopping it (`Glow`'s rule, LT:1407-1428), then atomic adds into the volume | new kernel; the glow texture unchanged | each frame while an emitter eases or a candle curve animates; otherwise when sources or terrain move | 0.1–0.3 ms |
| **Emitter table** | `emit_build.wgsl` from leaving and arriving cells (plant size, crown edges), emitters, and vine fades, into `EmitCell` slots by `cellEntry`'s hash | new kernel; `cellEntry`, `plantSize`, `crownEdge` and `entryEmit` unchanged (WW:567-650) | each frame | < 0.05 ms |
| **Sky-cut** | invalidated from the material records' boxes, as `encode_patch` does (RC:1526-1537) | existing | on edits | — |

### 4.5 The flip, budgets and withheld frames

Stage 1 §4.3 holds: one version, one flip, under RB-UNTANGLE-4's structure.

**The flip frame's order:**
1. upload the lists through the ring;
2. scatter;
3. upsert instances and colour rows;
4. expand, if any record changed;
5. canopy, if discs changed;
6. plant bytes;
7. compose of the dirty bricks;
8. hierarchy, roof, water marks and sky-cut;
9. glow and the emit table;
10. the core passes.

**Budgets:**
- **Compose:** at most `COMPOSE_BUDGET` = 32,768 bricks a frame. A plant step that dirties
  more finishes over the next frames, where the plant pass already draws the new cells. The
  volume's plant stamps, which give AO and shadows, catch up within a few frames (estimate:
  ≤ 70 ms). Terrain, water and mark bricks always go first, so they land at the flip.
- **Records:** `LIST_CAP` = 2²² records a list; a larger list goes whole (§4.6).
- **Sky:** one bounded bake dispatch a frame.

**Withheld frames** keep the dirty bits on the GPU; nothing is lost and nothing rebuilds whole
(P-23).

### 4.6 Resync and whole paths

| When | How |
|---|---|
| **Load or install** | The session builds whole lanes (`FieldFeed::reset_from`, stage 1 §2.3: about 30–80 ms on the pool), all instance records (estimate 15–50 ms) and all marks, instead of today's whole CPU pack on the session thread (P-25 shrinks). The terrain and mark lanes upload in 32 MiB slices, 16 frames, withheld. Then the compose runs every brick (four frames at the budget), then whole roof, hierarchy and canopy, glow, and all water stale. The sky bakes in the background; until it lands, the plane reads as open sky |
| **A list past `LIST_CAP`** | That lane goes whole from the encoder's image (material: the snapshot's material; fields: the producer's shadows; marks: the encoder's shadow) |
| **Generation reset** | The packets of another world are dropped, as now |
| **Device loss** | No CPU image of the texels remains. Recovery would be a new renderer restaged by the install path from the live world. As today, none is wired (WB:433-441); it is a separate follow-up |

---

## 5. Contracts between the packages

Each package owns its own Rust types. RF-SWITCH maps the encoder's records onto the GPU
packages' inputs. These layouts are the contract.

### 5.1 Records (RF-ENCODE produces; RF-WORLD consumes)

- **Lane lists.** `{ cells: Vec<u32>, vals: Vec<u8> }`, one per lane: material, water, pore.
  `cells` are in texture order `(z·h + y)·w + x`, unique and ascending.
- **Material.** The sim's `Material` code. RF-WORLD holds the code → `(r bits, a)` table that
  `texel_of_bytes` uses, built from `MaterialTable` at load.
- **Mark list.** `{ cells, words: Vec<u32> }`, with the word as in §2.6: bits 0–5 the `r`
  life bits, 8–15 `b`, 16–23 `a`, 24 present, 25 over plants, 26 b from canopy. A word of 0
  deletes.

### 5.2 Instances (RF-ENCODE produces; RF-LIFE consumes)

- **The record.** §2.2's fields as `#[repr(C)]` with 16-byte alignment. RF-LIFE fixes the bit
  packing in its first checkpoint commit; RF-ENCODE matches it at RF-SWITCH.
- **Removals** are slot lists.
- **The shape library.** Per shape: the first cell, a count, the top and the radius. Per cell:
  the offset (i8 × 3), tag, layer, material and grow rank. It is built by
  `ShapeLib::from_models(&ModelLibrary)` (RF-ENCODE) plus procedural glyph shapes on first use.
- **Colour rows.** `(ModelKey index, row)`.

### 5.3 Life bins (RF-LIFE produces; RF-WORLD consumes)

- `offsets: array<u32, bricks + 1>`;
- `cells: array<vec4<u32>>`, sorted by brick;
- `w0` = cell within the brick (9 bits) | priority (3 bits) << 9 | slot (20 bits) << 12;
- `w1` = `r` life bits | `b` << 8 | leaving << 24;
- `w2` and `w3` are reserved.

Priority: 0 over-plant mark, 1 plant, 2 leaving plant (dry only, no vine), 3 mark. RF-LIFE ORs
dirty bricks into RF-WORLD's dirty bit buffer, one bit per brick in u32 words.

### 5.4 The packet and the merge (RF-ENCODE)

`Prepared` gains `feed: FeedLists`:
- lane lists;
- mark list;
- instance upserts and removals;
- colour rows and shapes;
- vine fades and emitters;
- the slot → stand map additions;
- boxes.

`absorb` merges each list by its key, the newer winning:
- cell for lanes and marks;
- slot for instances, a removal beating an older upsert;
- key for rows.

A list past `LIST_CAP` makes that kind whole. The base check, give-back, recycle and generation
reset are unchanged (stage 1 §4.5).

---

## 6. The LED cube and Tachyon (plan item 5)

**Both keep the fixed renderer** (`design/archive/direction-2026-12-08.md`, "One app renderer"). It is a different process
and a different sink:
- `run_voxel --sink gpu` builds a non-hosted `VoxelGpuSink` with `pack_beside`
  (`crates/cubarium/src/voxel/mod.rs:2423-2441`);
- its target is the shim when the shim's socket exists
  (`crates/cubarium/src/sink/gpu/target.rs:14-27`);
- the shim takes finished frames only.

It shares no thread, lock or lane with the app, so nothing in the app waits on it. It keeps
`SnapshotCopier`, `Mirror`, `Stager` (SV:1783-1923) and `Packer`'s compose, unedited. The same
code is the CPU reference behind `pack_oracle` and every capture tool.

**What it shares is code.**
- **The CPU side.** No package edits `Packer`'s compose, `Stands`' stamping or `PlantTracker`.
  The encoder calls the pure helpers they already expose: `model_inputs`, `drawn_site`,
  `model_style`, `stamp_carcasses`, `place_vines`.
- **The shaders.** Every shader change sits behind the new `FEED_LIFE` and `FEED_WORLD`
  specialisation constants, which default off. The fixed renderer compiles today's shaders.
- **The check.** The fixed path's existing tests (`Stager`, `pack_beside`, the shim and target
  tests) pass unedited in RF-SWITCH's done check.

---

## 7. Verification, by what is visible (plan item 6)

**Side-by-side captures, for Wrysk** (RF-PROOF builds the tool; RF-SWITCH runs it).
- **What runs.** Main at RF-SWITCH's merge base against RF-SWITCH's tip. Both run the real app
  hidden, or the headless hosted capture: whichever RF-PROOF finds draws the app's
  `core_only` look.
- **Worlds.** World 5, and a small torus world from the test saves.
- **Matching.** The same save, the same paused tick and the same cameras:
  - near orthographic over a forest;
  - far orthographic;
  - a free low angle into crowns;
  - a glowcap cave at night.
- **Stills.** Labelled sheets with the labels in a header band: "main: CPU compose", "feed: GPU
  world".
- **Motion.** A 10 s orbit side by side as real-time MP4 (x264 yuv444p crf 12) for each world,
  plus:
  - a shower;
  - a plant step, to show grow-in;
  - a dig.
- **Diagnostic.** A texel diff per kind (terrain, water, plant, mark), with no threshold. It is
  the readback of the volume against the CPU full pack of the same world and tick.

**The live bench on World 5** (`scripts/render-bench/submit.py`, the 5090 lane, the four
weather windows):
- **B0:** main now (`bc32108d`). The last live bench predates RB-PACK-2 and RB-PACK-3.
- **B1:** RF-SWITCH's tip.
- **Keys:**
  - `world_versions_s`, camera fps, sim ticks/s and step ms;
  - the post ms and producer ms;
  - encoder p50, mean and max, with phase laps;
  - list records and bytes;
  - GPU ms of the scatter, expansion, compose, canopy, glow and emit passes (timestamps);
  - `scrub_fixed_texels`;
  - the plant cell count;
  - RSS and VRAM.

**Functional tests of the mechanisms** (from the independent passes, §9):
- the scatter applies a list;
- resync after a dropped or capped list;
- instances follow their stands: grow, thin, turn, die and are removed, and a slot is reused
  only after its fade;
- marks win and lose by priority;
- the merge by key;
- the scrub heals a deliberately stale brick.

**Diagnostics, never gates:** `pack_oracle`, the texel diff, and `scrub_fixed_texels`.

---

## 8. Expected bench (plan item 8)

Everything below is an estimate. The basis: the RB-PACK live bench (audit §14) and its phase
medians (audit §7, dry still and downpour; the orbit and flood phases are scaled), stage 1
§2.2's post cost, and the note's §4 GPU costs.

| | Dry still | Dry orbit | Downpour | Flood |
|---|---|---|---|---|
| Pack p50 now (measured) | 137 | 187 | 137 | 197 |
| **Encoder p50 expected**: stand compare + ground marks + vines + terrain lap + meshes, plus about 3 ms of encoding | **~35–45** (9.8 + 8.2 + 6.4 + 9.7 + 1.5 + 3) | **~40–50** | **~35–45** (9.6 + 10.3 + 5.4 + 7.4 + 1.3 + 3) | **~40–55** |
| Pack max now (measured) / expected on a plant step | 961 / ~80–150 | 807 / ~80–150 | 724 / ~80–150 | 499 / ~80–150 |
| Session post ms now (measured) / expected | 36.3 / ~5–9 | 32.7 / ~5–9 | 33.1 / ~5–9 | 28.8 / ~5–9 |
| Sim step ms (measured; unchanged here) | 87.9 | 58.5 | 83.8 | 308.9 |
| Sim ticks/s now (measured) / expected: 1000 / (step + post) | 9.5 / **~10.5** | 14.8 / **~15.5** | 9.6 / **~11** | 3.0 / **~3.1** |
| World versions/s now (measured) / expected: the encoder is faster than a step, so one version a tick | 4.25 / **~10** | 3.50 / **~15** | 5.52 / **~10.5** | 2.98 / **~3** |
| Camera fps now (measured) / expected | 54.6 / same | 57.2 / same | 54.7 / same | 42.8 / same |

**Notes:**
- **GPU per frame.** About 0.3–1 ms amortised at about 10 versions a second; about 3 ms on a
  plant-step frame, at 160 × 90. The 4K budget on the 5080 (P-39) stays unmeasured. A 4K run of
  B1 on the 5090, scaled, is the first measure.
- **RAM.** About 1.5–2 GiB less: the Mirror (512 MiB and more), `master` and the twin (512 MiB),
  the whole-packet peaks (512 MiB), `PlantTracker`'s and `Delta`'s bit sets, and the snapshot
  soil copies.
- **VRAM.** About +0.35 GiB: lanes +512 MiB, life about +100 MiB, back image −256 MiB; the sky's
  back plane adds 64 MiB while a whole bake runs.
- **Model check.** The sim-ticks model (1000 / (step + copy share)) reproduces today's 9.5
  ticks/s dry still.

---

## 9. Packages (plan item 7)

**Order.** RF-WORLD ∥ RF-LIFE ∥ RF-ENCODE ∥ RF-PROOF → RF-SWITCH → B1 and captures → merge.

**No shared files.** RF-WORLD and RF-LIFE split `crates/cubarium-gpu` as listed below.
RF-ENCODE touches only `crates/cubarium`. RF-PROOF touches only scripts and one example.

**The app works after each merge.**
- The first four add code that only their tests and tools use. The app keeps today's path.
- RF-SWITCH switches the app and deletes the old hosted path in the same merge.

**For every brief.**
- Builds, GPU suites, World 5 runs and benches are labd jobs.
- Timing goes on the 5090. The 5080 takes only small proven checks.
- No worker call waits more than 5 minutes. Longer work is submitted, and the worker hands
  back.
- The commit message is the report.
- **Independent tests.** One Codex (xhigh) pass per build package, from the behaviours below.
  It is written against the package's interface checkpoint and run once. It never pins a pixel
  value, a hash, or a tuned default.

### RF-WORLD: the GPU world (cubarium-gpu)

- **Interface:**
  - `WorldFeed::new(gpu, dims, wrap_z, materials)`;
  - `stage(&LaneLists, &MarkList)`;
  - `record_apply(encoder, upload)`;
  - `record_compose(encoder, volume, &LifeBins, canopy, budget) -> ComposeStats`, which
    includes the hierarchy, roof and water derives;
  - `record_scrub(encoder, bricks)`;
  - `upload_whole(slices)`;
  - `SkyResident::{bake_step(encoder, budget), bake_region(box)}`;
  - `LifeBins` (§5.3) and the dirty-bit buffer;
  - doc-hidden readbacks: `read_volume`, `read_terrain`, `read_roof`, `read_bricks`.
- **Files:**
  - `crates/cubarium-gpu/src/wgpu_backend/{world_feed.rs (new), voxel.rs, upload.rs,
    render_core.rs, sky_bake.rs}`;
  - `crates/cubarium-gpu/src/voxel.rs`;
  - `shaders/{feed_scatter.wgsl, feed_compose.wgsl, rcore_roof.wgsl (all new),
    rcore_bricks.wgsl, sky_bake.wgsl}`;
  - tests.
- **Lane:** `renderer-worker`.
- **Test behaviours:**
  - **Scatter:** any lane list writes exactly its bytes and leaves the cell's other lanes and
    every other cell alone, including four cells of one word in one list; empty, first and
    last cell, and spilled ring slots.
  - **Compose:** for hand-built lanes, marks and bins, every texel follows §4.2's priority
    rule against a small Rust reference written from this plan; bricks at the world's edges.
  - **Hierarchy:** list-driven blocks equal a whole rebuild after edits.
  - **Roof:** equals `roof_table` after solidity edits (stage 1's roof cases).
  - **Scrub:** a brick made stale by hand is fixed within one lap and counted.
  - **Sky:** the resident bake equals the existing read-back bake's plane on a small world; a
    region re-bake after a dig equals a whole re-bake there.
- **Done check:** the cubarium-gpu GPU suite and the tests pass on the 5090; a labd job
  compiles the new pipelines on eidolon's 3070 and records the result; timestamps of a
  100,000-record scatter and a 4,096-brick compose.

### RF-LIFE: plants on the GPU (cubarium-gpu)

- **Interface:**
  - `LifeFeed::new(gpu, dims, wrap_z, &ShapeLib)`;
  - `upsert(&[GpuInstance])`, `remove(&[u32])`, `colour_rows(..)`, `vine_fades(..)`,
    `mark_emitters(..)`;
  - `record_expand(encoder, terrain, dirty) -> LifeOut { cells, bins, crowns, emitters }`;
  - `record_canopy`, `record_plant_bytes`, `record_glow(clock, gains)`,
    `record_emit_table(clock)`;
  - the plant pass reading `LifeOut.cells` indirectly;
  - `FEED_LIFE` in the walk and the plant shaders;
  - instance-slot picks.
- **Files:**
  - `crates/cubarium-gpu/src/{plants.rs}`;
  - `crates/cubarium-gpu/src/wgpu_backend/{life_feed.rs (new), geometry.rs,
    render_core/life.rs, render_core/fine.rs, mesh_core/mesher.rs}`;
  - `shaders/{life_expand.wgsl, canopy_build.wgsl, glow_build.wgsl, emit_build.wgsl (all new),
    rcore_plant.wgsl and its includes, rcore_life.wgsl, world.wgsl}`;
  - tests.
- **Lane:** `renderer-worker`.
- **First:** run `crates/cubarium/examples/plant_census.rs` on World 5 (labd) to size the cell
  buffers; it records the count.
- **Test behaviours:**
  - **Expansion:** an instance's cells equal `stamp_plant_turned`'s cells (MO:963-977) for every
    quarter turn, fill and band, on small models, at the x seam and the z seam of a torus. The
    hash may differ; then the count per layer is compared within a stated tolerance.
  - **Lifecycle:** a fill change makes exactly the dropped cells leave and the new ones arrive.
    A removed instance's cells all leave, and its slot is gone after the window.
  - **Colour:** a fade is continuous and ends on the new row.
  - **Canopy:** the plane equals `Canopy::build` (LT:1071) for hand-placed discs, including
    the merge past four steps and the z wrap.
  - **Glow:** equals `Glow::build` on small terrain with walls, within float rounding.
  - **Emitter table:** every arriving and leaving cell is found by `cellEntry`.
- **Done check:**
  - the GPU suite and the tests pass;
  - eidolon compile job;
  - a headless still of a small forest rig through the GPU expansion beside main's stamped
    picture, for the parent to look at.

### RF-ENCODE: the producers and the packet (crates/cubarium)

- **Interface:**
  - `sink/gpu/feed.rs` (new): `FieldFeed` and `FieldDelta` (stage 1 §2 and RF1-FEED's
    interface), plus material records from the edit log;
  - `sink/gpu/encode.rs` (new):
    - `Encoder::{new(cfg, &ModelLibrary), whole(view, flora, fauna) -> Encoded, encode(&PackSnapshot) -> Encoded}`;
    - `Encoded` (§1.2, §5);
    - `ShapeLib::from_models`;
    - the slot table;
    - the mark shadow;
    - colour rows reusing `model_style`;
    - `MeshPrep` classes from material and marks;
  - `Prepared.feed` and the merge by key (§5.4);
  - `FeedImage`, a CPU applier of `Encoded` for tests;
  - `SnapshotCopier::fill_scene` (parallel parts, the P-09 fix).
- **Files:**
  - SN;
  - `feed.rs`, `encode.rs` (new);
  - PR (`Prepared`, `absorb`, `publish_with` only);
  - ST and AN (make the needed helpers `pub(crate)`; no behaviour change);
  - MC (`MeshPrep` class source);
  - tests.
- **Lane:** `renderer-worker`. The producer runs on the sim's pool.
- **Test behaviours:**
  - **Shadows:** the producer's shadows equal a fresh quantisation of the live world after any
    tick sequence (stage 1 RF1-FEED's cases).
  - **Applier:** `FeedImage` fed every packet equals the live world's lanes, marks and
    instance set, every tick, on small worlds with showers, digs, builds, plant steps, deaths
    and torus seams, and at 10×.
  - **Merge:** any order of publishes, takes, skips and give-backs leaves the adopted image
    equal to the newest packet's.
  - **Cap and reset:** a list past the cap arrives whole; a generation reset drops old lists.
  - **Slots:** stable while a stand lives; freed only after its fade.
- **Done check:** the cubarium CPU and cubarium-voxel suites and the tests pass; a labd job
  times the producer and the encoder on World 5 (dry, rain, a plant step).

### RF-PROOF: the capture tool and bench keys

- **Interface:**
  - `scripts/render-feed/side_by_side.py`: two builds, the same save, tick and cameras; sheets
    and MP4s as in §7;
  - the texel diff (a flag on `crates/cubarium/examples/feed_capture.rs`, new);
  - the new keys in `scripts/render-bench/{driver.py, test_summary.py}`.
- **Files:** only those.
- **Lane:** Codex (xhigh). Fully specified here.
- **Done check:** run on main against main, it gives identical sheets and a zero diff; its
  key parser passes `test_summary.py`.

### RF-SWITCH: the switch

- **Interface:**
  - PR `adopt` stages `feed` into `WorldFeed` and `LifeFeed`;
  - FC's flip records §4.5's order, with the budgets, and withheld frames keep their dirty bits;
  - HO's `LiveHook` posts with `FieldFeed`, and the encoder replaces `PackSide::prepare` in the
    hosted pack;
  - install builds the whole lists (§4.6);
  - picks by slot;
  - `CoreLook::app` takes `HardwarePlantMarch`;
  - stats keys in HO and `crates/cubarium-godot/src/renderer.rs`.
- **Deletes from the hosted path:**
  - `PackSide.mirror`, `owed`, and `Packer` use;
  - `master` and the twin;
  - `PlantTracker`;
  - the plant style use;
  - the hosted `SkyWorker` read-back;
  - the CPU canopy and glow;
  - brick packets and `write_upload` in adoption;
  - `brick_tiles` and the region cap;
  - the back image.

  All of them stay for the fixed renderer and the tools.
- **Files:** PR, FC, HO, SV (hosted wiring only), `voxel.rs` (RV) and `render_core.rs` (RC)
  wiring, `crates/cubarium-godot/src/renderer.rs`.
- **Lane:** `renderer-worker`. Concurrency: the hand-over and the flip.
- **Test behaviours:**
  - one version a frame: a frame never shows a version's terrain with another version's
    meshes;
  - withheld frames rebuild nothing whole;
  - a capped list and a generation reset resync;
  - after N adoptions on a small world, the GPU lanes equal `FeedImage`'s;
  - picks name the stand under the pointer.
- **Done check:**
  - the GPU and CPU suites pass, the fixed path's tests unedited;
  - B1 completes;
  - RF-PROOF's captures are made and looked at by the parent before Wrysk sees them.

---

## 10. Risks and questions (plan item 9)

### 10.1 Wrysk's

**Nothing here blocks the push.** Wrysk said the look is not the worry, so these come up only if
the captures show a visible difference. Each would be brought with the side-by-side:
- **Plants under water.** They are drawn by the plant pass under the water layer, not by the
  walk with its water tint (§2.4).
- **Plant shadows on terrain under the hardware sun.** They come from the march
  (`HardwarePlantMarch`), not the stop geometry (§2.4).
- **Crown outlines where two stands' crowns meet.** The edge is computed per instance, so it no
  longer breaks at a neighbouring stand's cell (§2.3). If the thinning hash is not ported
  exactly, which cells thin also changes, though not how many.
  **Wrysk's call (2026-11-01): match main.** The captures showed the per-stand edge striping World 5's
  Springturf meadows (an outline line at almost every x-border). Asked whether the feed should outline
  crowns as main does, Wrysk: "yeah lets fix". The edge breaks at any neighbouring crown of the same style
  (`crown_continues`), as main's does.

### 10.2 Engineering

| Risk | Answer |
|---|---|
| **Plants read differently** (thinning, bands, fades, canopy, glow) | Rules ported one to one from named functions; RF-LIFE's tests against those functions; the captures |
| **A stale texel** from a missed dirty brick, ghost expiry or a canopy change | The scrub heals within about half a second and counts what it fixed |
| **GPU cost and portability** | Lanes are plain storage buffers above the 128 MiB default binding (the device asks for the adapter's limits); atomics on them; CORE-3070 on eidolon (compile jobs in RF-WORLD and RF-LIFE; the app has no CPU fallback); `HardwarePlantMarch`'s cost (B1, with the BLAS fallback); the 4K budget (P-39) |
| **One large switch merge** | Three packages land unused first, each with its own tests. RF-SWITCH is wiring and deletion. `FeedImage` checks the lists before the GPU sees them |
| **Plant cell count on World 5 unknown** (the plant pass may already drop cells past 2¹⁸) | `plant_census` first in RF-LIFE; buffers grow to the count |
| **1024² worlds** | The lanes take 2 GiB. Brick-paged mark and terrain lanes are the fix, with S5's decision |
| **The encoder's CPU walks** (stand compare, ground marks, vines, effects, about 35 ms) | Under one sim step, so not the limit. Flora version marks remove them later |
| **The compose budget spreads a plant step over frames** | Only the volume's AO and shadow stamps lag, by ≤ about 70 ms. Terrain and marks always land at the flip |

### 10.3 Three biggest risks

1. **Plants read differently.** Their look is ported to WGSL. The captures decide.
2. **Stale texels** that only a long run shows. The scrub heals them and counts what it fixed.
3. **GPU cost and portability:**
   - 512 MiB of lanes;
   - plant shadows by the march;
   - eidolon's compiler;
   - the unmeasured 4K budget.
