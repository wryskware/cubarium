---
design_status: exploration
last_reviewed: 2026-10-21
decision_refs: []
---

# The free camera's particle effects: inventory and slices (2026-10-21)

RENDER-FX-PLAN plans the particle system the free camera lacks. It is a plan and an inventory. It
decides no look: every new or changed look is a question for Wrysk in §5, one each.

**Why now.** Wrysk (2026-10-20): "we wanna finish all the renderer rewriting before working on
[colony visuals], especially cuz the particle effects." The colony visuals waiting on it are in
`design/handoffs/colony-visibility-2026-10-20.md`: worker trails, the deterred-bite puff, the bud
swarm, and the resin-bead nest.

**What binds.**
- Art direction v0.1 (`design/art-direction/Cubarium_Art_Direction_v0.1.md:88`, `:192`, `:194`).
  Particles are atmosphere, never the subject, and never "equally bright noise". A depicted
  ecological event is driven by its sim event, not played as wallpaper.
- Nothing pops (memory `animation-never-pops`). Every effect fades on the frame clock.
- The walk stays byte-identical (render plan §3). The panel and the cube keep today's walk, so
  everything here is for the free camera only.

**What doesn't bind.** `design/architecture.md:97`'s "Decorative particles: at most 1,024; replace
oldest presentation-only effects" is a `leaning` (front matter) from the 2D cube era. Here it is a
starting knob, not a requirement.

## 1. Inventory

### 1.1 What the inventory shows

- **Every transient effect the voxel world has today is a per-pixel field, and the free camera
  already draws them all.** There are no particles. Each one is a hash of (cell, time slot) worked
  out in a shader: the rain, splashes, rings, foam, glints, the falls' streaks, fog and the bolt.
  RC-SKY and RC-WATER ported them (`rcore_sky.wgsl`, `rcore_water.wgsl`).
- **The one effect anchored on a single discrete sim thing is the lightning bolt.** It is one
  strike with a seed, a column and a time.
- **Only the 2D cube's care effects are particle-shaped.** They are a few eased crumbs per event
  (`care_effects.rs`). The voxel world has no care commands, so nothing there triggers them.
- **Effects no presenter draws yet:** spray or mist at falls, glow motes, the spore puff, and
  every colony effect.

### 1.2 The table

| # | Effect | Old code (file:line) | Trigger (sim state it reads) | Free camera today |
| --- | --- | --- | --- | --- |
| 1 | Rain streaks, 3 layers × 3 modes, curtain against bright sky | `voxel.wgsl:1643` `rainStreak`, `:1815` `weatherAt` | `WeatherView.mode`, `rain_m_per_s` → `rainK` | **Yes.** `rcore_sky.wgsl:326` `skRainStreak`, composed `:486–507`. Layers face the camera at fixed shares of the strip's depth (an RC-SKY study choice). |
| 2 | Rain veil, gusts | `voxel.wgsl:1632` `gustAt`, `weatherAt` | rain weights `rainH` | **Yes.** `rcore_sky.wgsl:468` |
| 3 | Splash crowns on open tops | `voxel.wgsl:1693` `splashAt` | rain modes; top open to the sky | **Yes.** `rcore_sky.wgsl:294` `skSplash`, `:470–485` |
| 4 | Rain rings on water | `voxel.wgsl:1173` `rainRing` | `rainK.w` (rate) | **Yes.** `rcore_water.wgsl:669` `rcRainRing` |
| 5 | Ripples and glints, foam | `voxel.wgsl:851` `rippleNormal`, `:1144` `foamAt` | flow field, sun | **Yes.** `rcore_water.wgsl:563–590` |
| 6 | Falling-water streaks, sheet spray density | `voxel.wgsl:1339` `fallStreak` | falls rule (`rcFallsV`) | **Yes.** `rcore_water.wgsl:520–527`, `:636–642`, `:346` |
| 7 | Ground fog, billowing top | `voxel.wgsl:1494–1573` | `WeatherView.fog` | **Yes.** `rcore_sky.wgsl:238` `skFogSpan`, `:276` |
| 8 | Lightning bolt, sky flash | `voxel.wgsl:1714–1746` `boltAt`; `weather.rs:38` `Strike`, `:119` `FLASH_DECAY_S` | `WeatherView.last_strike` (sim seconds, column, seed) | **Yes.** `rcore_sky.wgsl:356` `skBolt` (its 18-segment loop runs for every pixel while a flash lasts), flash `:170–206` |
| 9 | Stars, clouds | sky pass | day phase, cover | **Yes.** `rcore_sky.wgsl:96`, `:144` |
| 10 | Emitter glow: GLOW-EASE ramp, lantern flicker, glowcap candle | `voxel/glow_ease.rs:292` `flicker`, `voxel/candle.rs:77`, `world.wgsl:184` `emitCells` | stand states, frame clock | **Yes.** Shared world inputs (group 0), bloom `rcore_bloom.wgsl` |
| 11 | Lanternjaw lit lure | `voxel/animal.rs:1817`, `voxel/figure.rs:1120` | `founder_state.lure`, awake | **Yes**, as a figure (`render_core/life.rs`) |
| 12 | Light shafts (package V) | `volumetric.wgsl:1` | sun visibility, emitters | **No.** Off by default in both (`render_core/sky.rs:6`) |
| 13 | Flat-tier mist wisps in the upper sky | `voxel/present.rs:450`, `voxel.wgsl:712` | moisture knob, flat tier only | **No.** As in today's lit tier, clouds stand in for them |
| 14 | 2D cube: care crumbs and flecks | `care_effects.rs:3`, `:21` (8 events), `:25` (6 crumbs); `runner/care_runtime.rs:118` | applied care receipts | **N/A.** No care in the voxel world |
| 15 | 2D cube: rain streaks, top sparkles, water shimmer | `art_present/environment.rs:270–330`, `:135` | cell rain rate | **N/A.** Cube path |
| 16 | 2D cube: Lanternjaw lantern crests and charge | `lanternjaw/living.rs:380`, `envelopes.rs:45` | hunter phase | **N/A.** The voxel lanternjaw is #11 |
| 17 | Meal onset, hunter strike | `meal_present.rs:1`, `hunter_present.rs:1` | `fed`, `HunterView` | **N/A.** Poses, not effects (2D cube) |
| 18 | Godot | `game/world/legacy/emitter_lights.gd:2` (legacy OmniLights) | emitters | **N/A.** `game/` has no particles; legacy only |
| 19 | `sink/preview.rs` | `:1` (minifb net preview) | — | **N/A.** Shows frames, draws no effects |

### 1.3 New effects with no presenter yet

| # | Effect | Source of the event or state | Notes |
| --- | --- | --- | --- |
| N1 | Colony worker trails | `colony::grounds` (`cubarium-voxel-fauna/src/colony.rs:559`), `Ground`/`Hunted` `:533`/`:547`, `workers` `:270` | ~0.45 ms at 150 colonies × 300 hosts; once a tick is fine |
| N2 | Deterred-bite puff | `ColonyEvent::Deterred` (`colony.rs:1438`) | rare: ≤ ~33 an hour on the wide world |
| N3 | Bud swarm | `ColonyEvent::Bud { from, to }` | 32–217 a world-day |
| N4 | Resin-bead nest | the colony body's pose (`anchor_pose`, `colony.rs:288`, crate-private; the nest site is on `Ground`) | **A model, not particles.** It goes to the life pass as a figure; its night glow uses the bloom. |
| N5 | Mist or spray at the foot of falls | falls cells (`rcFallsV`'s rule) in the snapshot's wet set | not in any presenter |
| N6 | Glow motes near emitters at night | `emitCells` / stand glow | allowed by the art direction (`:194`), not wanted yet |
| N7 | Glowcap spore puff | needs a sim event for a paid parcel release (dossier `species-dossiers-2026-09-21.md:214`) | not in the sim |

## 2. The design

### 2.1 In five lines

1. **Fields stay fields.** Rain, splashes, rings, foam, glints, streaks and fog remain per-pixel
   hashes in `atmos` and the water pass. Particles are for effects anchored on a discrete sim thing:
   an event, a body, a path, a fall.
2. **Particles are stateless.** Each one is a pure function of its emitter record and the frame
   clock, computed in the vertex shader. The CPU sends a small emitter list each frame, and there is
   no GPU simulation state.
3. **One instanced draw of soft quads.** It runs after `atmos` and before the bloom, over the `lit`
   picture, depth-tested softly against the frame's front surface. Each particle takes the haze and
   fog to its own depth.
4. **Emitters come from a CPU presenter at the tick.** It reads the views the pack already reads,
   colony events included. Their weights ease on the frame clock, so nothing pops, and the budget
   trims by fading.
5. **Laps, LOD and the budget are laws of the core, and the bolt proves it.** Slice 1 carries the
   one existing discrete effect, the lightning bolt, onto the core at today's exact picture.

### 2.2 Where it sits in `render_core`

The order today is in `render_core.rs`:
1. primary, mesh or ray (`:1808`);
2. life (`:1895`);
3. water, copied back into `final_`/`surface` (`:1920–1952`);
4. sky: `atmos`, then the bloom (`:1979`, `render_core/sky.rs:360–373`, `:405`);
5. resolve.

**The particle pass goes between `atmos` and the bloom.**

- **Why that place.**
  - By then the `surface` output names the nearest thing in each pixel: terrain, plant, figure or
    water. Life and water write it (`rcore_figure.wgsl:21`, `rcore_plant.wgsl:17`, the water's
    copy). One depth source then hides a particle behind anything.
  - `atmos` has laid fog, veil and rain by the depth of what is behind. A particle drawn before
    `atmos` would take a far wall's fog. Drawn after, it takes its own:
    - the particle shader is composed after `rcore.wgsl` and `rcore_sky.wgsl`, as `atmos` is;
    - it calls `skFogDepth` and the haze for the segment from the eye to the particle.
  - Drawn before the bloom, emissive kinds can add to `bloom_src`, and their halo is today's bloom.
- **What it needs.**
  - `sky.rs` splits `record` into `atmos` and `bloom` halves.
  - `lit` and `bloom_src` gain `RENDER_ATTACHMENT`. They are rgba16float, `sky.rs:266–268`.
  - The particle pass is a render pass with two colour targets:
    - `lit`, with premultiplied "over" (additive for light kinds);
    - `bloom_src`, additive, written only by emissive kinds.
- **What stays under particles.** The rain streaks `atmos` drew at their fixed layer depths. They
  are thin, sparse and pale, so the misorder can't be seen (stated, not hidden).
- **A new timing stamp.** `STAMPS` 18 → 19 (`render_core.rs:363`).

### 2.3 GPU against CPU

- **CPU.**
  - It emits **emitters**, not particles: a list of at most a few hundred records, plus a
    polyline buffer for trails.
  - It allocates each emitter a range of instance slots and writes one `u32` emitter index per
    instance. That is 4 KB at 1,024 instances.
  - It uploads both each frame with `queue.write_buffer`.
- **GPU.** Instance `i` reads its emitter `e` and its slot `k`, and works out by kind:
  - its birth cycle: `cycle = floor((t − t0)/period + k/count)`;
  - its seed: `hash(e.seed, k, cycle)`, `world.wgsl`'s `cellHash` style;
  - its age, place, size, colour and alpha, as analytic motion per kind:
    - a burst (puff), a drift along an arc (swarm), a speck along a polyline (trail);
    - a plume at a point (mist), a wander in a box (mote);
    - a box over the bolt's bounds (bolt).
  - A slot that is dead now emits a degenerate quad.
  - This is the rain rings' slot-and-cycle law (`voxel.wgsl:1163–1200`), moved from cells to
    emitters.
- **Ruled out: a compute simulation with state.** It is not replayable from a capture's clock, it
  depends on frame rate, a pause has to freeze it, and none of the inventoried effects needs
  collision. If a later effect needs particles to react to terrain, it measures that then.
- **Ruled out: GPU-side spawning from fields** (splashes as particles). In a downpour, about 17k
  splashes are alive on the wide world at once (61k open tops × 0.4 × 0.72 alive). That is a field.

### 2.4 MSAA 4× and the mesh depth

- **The particles never meet the MSAA samples.** The mesh's 4× is resolved into `final_` and the
  surface output before `atmos`.
- **Particles are soft discs or capsules.** Their falloff is analytic and at least 1 px wide, so
  they antialias themselves, single-sample.
- **Depth:**
  - each fragment reads `surface.z`, the front depth after life and water;
  - it fades over `soft_vox` (a knob, about 0.5 voxel) in front of it, so it never makes a hard
    intersection line;
  - a fragment behind it is dropped.
- **At a silhouette pixel** the surface is the sample that covers at least half of it. A sub-pixel
  error there is hidden by the soft fade. Slice 1 checks this against a wall's edge.
- **Water.** A particle under the water surface is hidden, which is right for spray, puffs and
  swarms, all above the water. Particles under water (bubbles) aren't in the inventory.

### 2.5 How sim events reach it

- **A presenter, `crates/cubarium/src/voxel/effects.rs` (new; one submodule per family).**
  - The pack's `Packer` owns it, beside the figure track.
  - At the tick, it reads `VoxelView`/`FloraView`/`FaunaView` from the snapshot views
    (`sink/gpu/snapshot.rs:628`) and keeps the emitter memory.
  - On `set_clock` (`sink/gpu/voxel.rs:834`), every frame, it eases weights and calls
    `VoxelRenderer::set_particles`. That is the GLOW-EASE pattern of `set_emit_cells`
    (`wgpu_backend/voxel.rs:286`).
- **Colony events.**
  - The snapshot copies `colony_events` into `FaunaPart` and serves them in place of `&[]`
    (`snapshot.rs:664`).
  - The presenter keeps the last tick it read (handoff: "A presenter keeps the last tick it read").
- **`grounds`** runs once a tick, and only while a trail kind is on.
- **The bolt needs no CPU presenter.** `VoxelRenderer::set_weather` (`wgpu_backend/voxel.rs:228`)
  already holds `Weather.last_strike`, and the renderer makes the bolt's emitter from it. Slice 1
  never touches the `cubarium` crate.
- **Identity and time.**
  - An emitter's `t0` is sim time (event tick ÷ `TICK_HZ`).
  - Its seed is a hash of the event's identity: tick, colony and biter ids, or the strike's seed.
  - A recorded world replays the same particles, and a paused world holds them.
  - A snap (load, rewind) invents no history:
    - events older than their lifetime are dropped;
    - continuous emitters (trails, falls) start at weight 0 and ease in, as `meal_present.rs`
      treats a first observation.

### 2.6 Seams and laps of the ring

- **Places are unwrapped world voxels.** Polylines are stored continuously across the seam, so
  `x` may pass `W`.
- **Laps.** The vertex shader draws every instance on each lap the view meets. The lap list is
  `mesh_core::laps(view, dims, margin)` (`mesh_core.rs:677`), with the emitter's radius as the
  margin, and the frustum culls per lap. The cost is instances × laps: 1,024 × 8 at `ZOOM_MAX` is
  8k quads.
- **The bolt keeps today's rule:** only the copy nearest the eye (`skStrike`, `rcore_sky.wgsl:136`).
- **The slicer.** Particles above the visible top (`render_core.rs:1746`, `top`) are dropped,
  softly, as the cut terrain is. Slice 1 checks this with the life passes.

### 2.7 LOD at far zoom and 512²

- **Coverage is conserved.** A particle under 1 px is drawn 1 px wide, with its alpha scaled by its
  true area over the drawn area. Far zoom keeps its brightness per area and never shimmers.
- **Emitter collapse.** An emitter whose whole projected extent is under 2 px draws one speck,
  with the sum of its particles' coverage. The CPU decides this from the camera, per emitter per
  frame.
- **Culling.** The CPU frustum-culls emitters per frame. There are at most a few thousand trail
  paths at 150 colonies.
- **Bound (check):** an emitter's Σ alpha·area at LOD stays within 10% of the uncapped one.

### 2.8 The budget, and never popping

- **`[particles] max`** is the instance buffer's size, default 1,024 (architecture.md's starting
  bound). There is also a soft cap at 0.8 × max.
- **Over the soft cap, emitters fade out.** The weights of the lowest class ease down on the frame
  clock (`emit_fade_s`'s ease, `voxel/mod.rs:524`), oldest first.
  - The classes: event (puff, swarm, bolt), then stream (trail, mist), then ambient (mote).
  - An emitter is only removed at weight 0.
- **A new emitter starts at weight 0.** Denying it slots at the hard cap therefore shows nothing.
- **Every particle fades in and out by age.** The emitter's weight multiplies it.

### 2.9 Frame budget (render plan §1.10)

- **Estimate.** The pass is ≤ 0.1–0.3 ms at 1080p for 1,024 instances on 3 laps (est.).
  - The quads are small and the overdraw low.
  - Mist near the camera is the overdraw risk. Each particle's screen radius is capped (a knob,
    about 64 px), and near-plane particles fade out.
- **Against the plan's frames.** Normal view goes from 4.5–8.1 ms to +≤ 0.3 (est.). Far goes from
  8.1–17.8 ms, with the LOD in §2.7 holding the instance count flat with zoom.
- **The bolt gets cheaper.** Today's `skBolt` loops 18 segments for every pixel while a flash
  lasts. As a box over the bolt's bounds, it costs only the pixels near it.

### 2.10 Headless capture, replay and tests

- **Captures.**
  - They go through `RenderCore::render` (headless, `render_core.rs:2013`) and the hosted free
    examples.
  - A forced strike comes from the weather preview's loop (`sink/gpu/weather.rs:304`).
  - Synthetic emitters come from a test-only `Kind::Probe`, which no default draws.
- **Replay.** Particles hold no state, and emitter time is sim time, so a capture at clock `t` is
  the same picture every time.
- **The laws the test-author pass checks:**
  1. The same emitters at the same `t` give the same picture.
  2. No pops: the change in alpha per frame stays within a bound across emitter add and remove,
     a budget trim and a snap.
  3. Depth: hidden behind a wall, shown in front, with the soft fade continuous.
  4. Seams: a particle and a polyline across `x = W` stay continuous.
  5. LOD conserves coverage (§2.7).
  6. Slicer: dropped above the cut.
  7. With particles off, the picture changes 0 px.
  8. The walk is byte-identical.
  9. Bolt parity (slice 1).
- **Kernels** run at ≤ 160×90 first, with bounded loops.

### 2.11 Knobs

`[particles]` is a serde section beside `[light]`, with presentation knobs only:
- `on`;
- `max`;
- `soft_vox`;
- `max_px`;
- per-kind switches, each default off until Wrysk picks its look.

They aren't ecological numbers. If the parameter registry lists presentation sections,
`design/parameters.md` is regenerated.

## 3. The interface (so slices 1 and 2 can run in parallel)

**Revised 2026-10-21 after Astra's review** (`design/7_Research/astra-particles-review-2026-10-21.md`, 17 findings;
the parent's call on each is §3.2). This section supersedes §2 where they differ: particles are evaluated **on the
CPU** into quad instances (finding 17), the bolt **stays in `atmos`** (findings 10–11), and the interface carries
identity, a generation and explicit schedules (findings 1–4).

### 3.1 The types

`crates/cubarium-gpu/src/particles.rs` (new):

```rust
pub enum Kind { Probe, Puff, Swarm, Trail, Mist, Mote }   // no Bolt: it stays in atmos
pub enum Class { Event, Stream, Ambient }                // trimmed first: Ambient, then Stream, then Event
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EmitterId(pub u64);                           // presenter-assigned, stable for the emitter's life
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PathId(pub u32);                              // a path's points never change under one id
pub enum Schedule {
    Once { life_s: f32 },                  // one cohort born at start_s
    Repeat { period_s: f32, life_s: f32 }, // slot k is reborn every period, phase from (seed, k) only
}
pub struct Emitter {
    pub id: EmitterId,
    pub kind: Kind,
    pub class: Class,
    pub seed: u32,            // look randomness only, never identity
    pub schedule: Schedule,
    pub start_s: f64,         // unwrapped sim seconds: births begin
    pub stop_s: Option<f64>,  // births stop; particles alive then finish their life. None while emitting
    pub weight: f32,          // the presenter's ecological weight 0..1, analytic in sim time
    pub anchor: [f32; 3],     // world voxels (x along the ring, y up, z depth), canonical lap 0 <= x < W
    pub to: [f32; 3],         // per kind, relative to anchor: Swarm target point, Puff direction
    pub path: Option<PathId>, // trails: points relative to anchor, continuous across x = W
    pub count: u16,           // slots asked for; slot k's phase and seed depend on (seed, k) only
    pub size_vox: f32,
    pub bound_vox: f32,       // conservative radius round anchor: path, motion and particle support
    pub tone: u8,             // index into the kind's look table
}
pub struct Packet<'a> {
    pub generation: u64,      // changes on load, world switch or seek: the renderer clears everything
    pub sim_s: f64,           // unwrapped sim seconds this frame (held while paused)
    pub emitters: &'a [Emitter],                 // the COMPLETE set, sorted by id
    pub paths: &'a [(PathId, &'a [[f32; 3]])],   // every path an emitter in the set references
}
impl VoxelRenderer {
    pub fn set_particles(&mut self, packet: &Packet);
    pub fn particle_revision(&self) -> u64; // bumps when a drawn particle can have moved; idle when none live
}
```

### 3.2 Who owns what

- **Presenter (P2):** which emitters exist, their ids, schedules, `start_s`/`stop_s`, anchor, path and ecological
  `weight`. Weight is an analytic function of sim time from timestamped transitions (fade in from `start_s`, out from
  `stop_s`), so a pause holds it and replay at the same `sim_s` gives the same value. An event's position is captured at
  its first observation by the presenter (an approximation when snapshots were skipped; say so in the code). Same-tick
  events are taken as one group before the cursor advances. A new `generation` (from the snapshot's world identity)
  clears cursors and history; no history is invented after a load or a ring gap. Ecological save formats don't change.
- **Renderer (P1):** admission, the budget and retirement. An emitter left out of a packet **retires**: births stop
  at that `sim_s`, its descriptor and path are kept until its last particle's life ends, then it is dropped. The
  renderer's own budget multiplier starts at 0 when an emitter is admitted and eases on the frame clock with a finite
  end; retiring emitters keep their slots until they finish; shrinking the buffer waits for fades. Trim order is class,
  then age, then id. Trimming never changes `count` or any surviving slot's phase.
- **Evaluation (CPU, in the renderer):** each frame, every admitted emitter's particles are evaluated from (seed, slot,
  age in sim seconds); laps are expanded per emitter from `bound_vox` (submitted instance = (emitter, slot, lap));
  culled to the view; sorted back to front by view depth, ties by (id, slot, lap); uploaded as compact quad instances.
  `[particles] max` caps submitted instances. Subpixel particles draw with area-scaled alpha; no hard collapse in P1.
- **GPU:** projection, a coverage-aware visibility test against the scene's front depth **and** the water's entry depth
  (`min`, one linear view-depth convention: `bitcast<f32>(surface.z)` as `mesh_shade.wgsl` writes it, the water pass's
  `outWater.r`), a soft front fade, haze and fog at the particle's own depth, one premultiplied-over blend (additive
  kinds write zero alpha with their radiance), and opaque coverage attenuating `bloom_src`. A slicer cut is passed as
  an explicit cut-active flag plus `top`; new effects fade in a band below the cut.
- **Hosted frame:** the free camera's redraw key includes `particle_revision()`, so a still camera redraws while
  particles move, and nothing redraws when none are live.

### 3.3 The parent's calls on Astra's findings

1 adopt (ids, generation, retirement by omission, two weights, class carried, id ties). 2 adopt (unwrapped sim
seconds, relative age uploaded, analytic fades; the no-pop law holds for continuous clock advance; a seek or generation
change is a cold start). 3 adopt (schedules, count-independent slot phase, stop = births stop, immutable path ids).
4 adopt (`bound_vox`, units, canonical lap). 5 adopt (`particle_revision`). 6 adopt in P2 (the snapshot carries the
larval host summary `grounds` needs, or grounds are computed from the full sim view at snapshot time while a trail
kind is on; a test compares them with live grounds). 7 adopt, narrowed (determinism = identical packets; first-
observation positions; same-tick groups; no save change). 8 adopt (`min` with water entry depth). 9 adopt (P1 picks
a coverage-aware test and documents its error; tests while panning over foliage, diagonal walls, figures, water
edges). 10–11 resolved by leaving the bolt in `atmos`: P1's proof is the Probe kind. 12 adopt (single blend, stable
back-to-front order, bloom attenuation). 13 adopt. 14 adopt (no collapse in P1). 15 adopt (CPU lap expansion). 16
adopt (report base and submitted counts, shaded area, CPU prep, upload and GPU time; `Timings::from_stamps` and
`frame()`). 17 adopt (CPU evaluation).

## 4. Slices

**The rules for every slice:**
- **Setup.** Its own worktree and branch off main, the target seeded by `scripts/seed-target.sh`,
  commits with explicit paths. The parent merges.
- **Running work.** No tool call over 5 minutes (`timeout 270`); labd for longer.
- **Windows.** Headless only.
- **`unsafe`.** None beyond `rtx_token.rs`.
- **The walk stays byte-identical.**
- **Looks.** Every look choice goes to Wrysk as MP4s (x264 yuv444p crf 12, today | new, side by
  side), and its kind ships **off** until he picks.

| Slice | Agent | Files | Check |
| --- | --- | --- | --- |
| **P1 PARTICLE-CORE** (core + Probe; the bolt stays in `atmos`, §3) | renderer-worker (high) | new `render_core/particles.rs`, new `shaders/rcore_particles.wgsl`, new `src/particles.rs` (§3); `render_core.rs` (the pass between `atmos` and the bloom, a stamp); `render_core/sky.rs` (split record; `RENDER_ATTACHMENT` on `lit`/`bloom_src`; `SkyLook.bolt`: `Atmos` reference or `Particles`); `rcore_sky.wgsl` (`skBolt` reachable from the particle kind, skipped in `atmos` when ported); `wgpu_backend/voxel.rs` (`set_particles`; bolt emitter from `set_weather`); `sink/gpu/warm.rs` (pipeline warm-up) | **Bolt parity:** `Particles` against `Atmos` under a forced strike at a–e and b-slice, 0 px or mean ≤ 0.5/255 and p99 ≤ 4 (MESH-PRIMARY's bound), or stop and ask. Probe kind at 1,024 and 8,192 instances: times at b, d, e and 512² far. Particles off: 0 px. Depth against a wall's edge, the seam, the slicer cut. `hosted_free_warm` doesn't regress. |
| **P2 FX-FEED** (sim to emitters, no picture change) | opus-medium | `sink/gpu/snapshot.rs` (copy `colony_events` into `FaunaPart`, serve them at `:664`); new `voxel/effects.rs` + `voxel/effects/colony.rs` (last tick read, Deterred/Bud/`grounds` → emitters with `Kind::Probe` tones only, every kind off); `sink/gpu/voxel.rs` (`Packer` owns it; `set_clock` eases and uploads); `voxel/colony_render_tests.rs` if a law moves | **Runs parallel to P1** against §3 (P1 lands `particles.rs` first, or P2 stubs it identically). One emitter per Deterred, none re-emitted after a later tick, bounded memory. `grounds` only while a trail kind is on. A snap invents no history. The default picture changes 0 px. Merges after P1. |
| **P3 COLONY-FX** (trails, puff, swarm) | renderer-worker (high) | `shaders/rcore_particles_colony.wgsl` (kinds Puff, Swarm, Trail), `voxel/effects/colony.rs` (trail polylines: nest → down the home trunk → across the ground → up the host to its site; specks ∝ workers × the host's `kills_per_h` share) | After P1 and P2. MP4 candidates for §5 Q1–Q3, today \| new, on a colony-soak world. Kinds off until he picks. Time with 150 colonies at d and e. Budget trim seen fading, not cutting. |
| **P4 FALLS-MIST** | renderer-worker (high) | `shaders/rcore_particles_water.wgsl` (Mist), `voxel/effects/falls.rs` (fall feet from the snapshot's wet set by `rcFallsV`'s rule, clustered by run, rate ∝ the fall's fill) | After P1; **parallel with P3** (own files). Only on Q4's yes. MP4 candidates. The CPU scan stays ≤ 0.3 ms a tick on the wide world (or runs every 4th tick). |
| **P5 MOTES** | renderer-worker (high) | `shaders/rcore_particles_ambient.wgsl` (Mote), `voxel/effects/motes.rs` (from the emit cells at night) | After P1; parallel with P3 and P4. Only on Q5's yes. Ambient class, so trimmed first. |
| **PARTICLE-TESTS / FX-FEED-TESTS** | test-author | `render_core/core_tests/particles.rs`; `voxel/effects` tests | Trail P1 and P2 (§2.10's laws). |

**Merge order:**
1. P1, then P2.
2. Then P3, P4 and P5 in any order. They touch only their own kind files and effect submodules,
   plus one registration line each in `rcore_particles.wgsl` and `effects.rs`.

**What needs no decision:** P1, which is the bolt at today's picture plus the mechanics, and P2,
which is wiring with no picture change. Everything in P3, P4 and P5 waits on a look.

**The nest (N4)** is outside this system. It is a life-pass figure and goes with the colony
visibility work after these.

## 5. Questions for Wrysk (one at a time; each shown as an MP4 before he decides)

1. **Worker trails:** the specks' colour, size, density and speed, and whether a trail crosses the
   ground between trees or only shows on bark and vine.
2. **Deterred-bite puff:** colour, size, speed and how long it lasts. Does it hang where the bite
   was, or follow the biter's mouth?
3. **Bud swarm:** colour, cloud size, density, drift speed, and the height of its arc from the
   mother tree to the new one.
   **Wrysk's picks (2026-10-25)** from the COLONY-FX clips
   (art/gen/runs/colony-fx-2026-10-21/mp4/colony-fx-{trails,puff,swarm}.mp4): trails **C** (amber
   sparks), puff **A** (cyan shimmer), swarm **C** (amber knot), "cuz it should match the color of
   the worker trails, but most werent very visible anyway". On by default (the Settings slider's
   Medium); the values are `ColonyFx::default`.
4. **Falls mist:** does he want spray or mist at the foot of falls at all? If yes, its look.
5. **Glow motes:** does he want atmospheric motes near glowing plants at night? The art direction
   allows them; nothing asks for them yet.
6. **Rain in the free camera:** keep today's camera-facing rain layers (they move with the camera
   when it orbits), or try world-space rain that parallaxes as the camera moves?
7. **Spore puff:** does he want glowcaps to puff spores when a parcel is released? That needs a new
   sim event first.

The LED cube's treatment of the colony effects (handoff) stays a cube-lane question. This plan
changes the free camera only.
