# GPU-WATER-D: what the water needs from a GPU device (2026-11-02)

For the session that owns `crates/cubarium-gpu` (the app's shared device). Written by GPU-WATER-D
(branch `gpu-water-d`, commit fb07cb04; scoping note `design/7_Research/gpu-water-scoping-2026-10-31.md`
§6/§10; Wrysk's go 2026-11-02). Exploration, not a decision: nothing here asks the shared device to
change yet.

**Where it stands.** The GPU water opens **its own** headless Vulkan device today
(`cubarium_water_gpu::Gpu::open`, `crates/cubarium-water-gpu/src/lib.rs`), on the high-performance
adapter or the one `CUBARIUM_GPU` names, from the sim's water leg, only when
`world.water_backend = "gpu"` (the default since GPU-WATER-DEFAULT, below). The renderer still reads the CPU mirror (the world's
own `free`), so nothing is shared between the two devices. This note lists what a move onto the
shared device would take, if one is wanted (zero-copy water for the water shade is the only reason
found so far).

Not yet measured: the first GPU run is labd job `1102-081419-gpu-water-d-evidence-17e3`. Its
`vram_bytes` (the agreement bench's summary, `runs/gpu-water-d-2026-11-02/evidence/job/run/report.txt`)
replaces the World 5 estimate in (c).

**GPU-WATER-DEFAULT (2026-11-02, Wrysk: "turn on the gpu water by default now and if something
goes wrong we can adjust then").** `gpu` is the default, and every config and save now writes
`water_backend` (cpu or gpu), so a document without the key is from before the flip and loads as
the GPU. Three runs open no device and step the water on the CPU, said once
(`crates/cubarium-water-gpu/src/guard.rs`, checked by `Gpu::open` before any wgpu instance
exists): `CUBARIUM_WATER_GPU=off`; an agent's run (`CLAUDECODE=1`, which labd sets on every task, or
any `CODEX_*`) that does not name a card with `CUBARIUM_GPU`; and a test binary (`target/*/deps/`,
or `NEXTEST`) without `CUBARIUM_WATER_GPU_TESTS=1`. labd (`scripts/lab/labkit/daemon.py`, `prepare`)
sets the kill switch on every task off a GPU lane and on the 5080 lane unless the spec asks for
`CUBARIUM_WATER_GPU=on`, and names the lane's card in `CUBARIUM_GPU` on the 5090 and 3070 lanes. An
A/B whose arms all resolve to GPU water and none takes the 5090 lane runs both on the CPU; one
that would run the backends differently still needs every GPU arm on the lane
(`scripts/lab/labkit/kinds/ab.py`). Wrysk's own launches (no agent variables) open the
high-performance adapter, as before.

## (a) Features

| feature | need | why |
|---|---|---|
| `SHADER_INT64` | **required** | u64 heads (`row * 2^30 + fill`) and volumes in WGSL. The atomics stay 32-bit (u64 sums are carried over u32 pairs), so no `SHADER_INT64_ATOMIC_*`. |
| `TIMESTAMP_QUERY` (+ `_INSIDE_ENCODERS`) | optional | GPU ms a tick, and per kernel with `CUBARIUM_WATER_GPU_PROFILE=1`; already in `request`'s mask. |

`request` (`wgpu_backend.rs:366-371`) ANDs its wanted mask with the adapter's. `SHADER_INT64` would
join that mask, and the water would check the opened device's features before using it: where the
card lacks it, `world.water_backend = "gpu"` falls back to the CPU, logged once (what happens now when
`Gpu::open` refuses). Ray queries (`app_extras`, :181, retried without) are independent of the water.

## (b) Limits beyond what `request` already raises

- **Storage buffers a stage: 12.** Eleven in group 0 (free, wet, geo, colinfo, q, faces, column
  slots, masks, globals, io, accumulators) and the indirect arguments in group 1 for the pipe plan.
  `request` raises to `min(12, adapter)`, floored at 8: equal to the need, so on an adapter that
  allows fewer than 12 the water must fall back (it checks before building).
- **Max buffer size / max storage binding:** the largest binding is `free`, 4 B a cell: 256 MiB at
  World 5, over wgpu's default 128 MiB binding. `request` already takes the adapter's values.
- **Workgroups:** every dispatch is 1-D, 64 threads, one thread a column (`plane / 64` groups: 4096
  at World 5; the default 65,535 per dimension allows 4.2M columns, 2048×2048). Five kernels are
  single-thread. No workgroup memory. Defaults suffice.
- **Bind groups: 2**, uniform 192 B. Defaults suffice.
- **Indirect dispatch:** the pipes' later steps are `dispatch_workgroups_indirect` from a plan the
  GPU writes (up to `max_steps`, 16, a substep: up to 64 a tick at 4 substeps). The water's own
  instance turns off `InstanceFlags::VALIDATION_INDIRECT_CALL` (the plan never writes past the dense
  group count). On a shared instance with it on, each indirect call costs wgpu one more validation
  dispatch: tolerable (small), but say so.

## (c) VRAM

World 5 is 512 × 256 × 512 (W × H × D): 262,144 columns, 67.1M cells, 8 mask words a column. The
estimate from the layout (`GpuWater::new`, `Options::for_world`: delta/touched caps = cells/16,
confined = cells/64, writes = cells/16, clamped at 8M/8M/4M/16M):

| buffer | per | World 5 |
|---|---|---|
| `free` (fills, u32 fixed point) | 4 B a cell | 256 MiB |
| `masks` (changed, full, confined) | 3 bits a cell | 24 MiB |
| `geo` (solid, soil) | 2 bits a cell | 16 MiB |
| `wet` | 1 bit a cell | 8 MiB |
| `acc` (touched bits + local-rule proposal/net slots + drives) | 1 bit a cell + 2×tcap + 4×ccap words | 56 MiB |
| `io` (delta list 2×cap, CPU writes, infiltration table/rooms/got, spring, unplaced) | ~cells/16 × 12 B + 16 B an infiltration entry | ~53 MiB |
| `colu` (stack, slot bases, pipe outflows) | 48 B a column | 12 MiB |
| `cf` (face discharges, λ, sky row) | 16 B a column | 4 MiB |
| `q` | 8 B a column | 2 MiB |
| `colinfo` | 4 B a column | 1 MiB |
| params, globals, indirect | — | < 1 KiB |
| **device total** | ~6.4 B a cell + 76 B a column | **~432 MiB** |
| `staging` (MAP_READ: host memory on a discrete card) | glob + lists + q + cap × 8 B | ~35 MiB |

Scaling: linear in cells until the caps clamp (past ~134M cells only `free` and the masks grow).
512 × 128 × 512 ≈ 216 MiB; 1024 × 256 × 1024 ≈ 1.6 GiB. Against the app's 5.0–5.9 GB at 4K on the
5080, World 5 adds ~0.43 GB (~5.4–6.3 GB, inside the 6–8 GB 4K target). Two cheap cuts if it
matters: the delta list at cells/32 (−16 MiB) and the touched slots at cells/32 (−16 MiB); `free`
stays u32 (the exactness of the books needs it).

## (d) Queue use a tick

All on the sim's water-leg thread, once a tick (60 Hz), beside the bio leg:

1. `queue.write_buffer`: the params (192 B), the tick's spring sources, the infiltration rooms
   (4 B an entry), the CPU's writes since the last readback (2 words a cell + 3 a column; past
   `wcap`, a full re-upload of `free`), terrain on an edit only.
2. One encoder: one compute pass (≈ 300 dispatches at 4 substeps: rain rounds, evaporation, then a
   substep's infiltrate, fall, spring, pipe scan/plan/steps, the local rule's heads, 4 drive passes
   and 5 walks), then copies of the globals, lists and the delta list (8 B a changed cell, sized by
   last tick's count) into `staging`.
3. One `submit`, `map_async`, `device.poll(Wait { submission })`: the tick's one sync. A delta list
   longer than the estimate costs a second copy and map (`Tick::resyncs`); one past its cap reads
   `free` whole (`full_refresh`).

On the shared device this submission queues behind whatever frame the renderer submitted first
(wgpu exposes one queue), so the water's wait would include up to a frame's GPU work, and a water
fault would be the renderer's device loss. Its own device keeps both apart (the driver time-slices
the two contexts). That is why it has its own today.

## The AMD data point (eidolon, Navi 10, RADV)

A data point, not a gate (Wrysk 2026-11-02: "eidolon has a pretty old card so if it doesnt work i
dont necessarily want to stop the effort"); no u32-pair fallback is built, the CPU is the fallback.

- Spike pipelines (commit 9d3a9c4c): job `1102-071728-gpu-water-d-amd-7a92`, outputs
  `runs/gpu-water-d-2026-11-02/amd/job/run/` (`vulkan.txt`: shaderInt64 and limits; `selftest.log`,
  `phases.txt`; marker `AMD-DONE`).
- D kernels (fb07cb04): job `1102-081437-gpu-water-d-amd-d-2b39`, the agreement bench on the small
  generated world, outputs `runs/gpu-water-d-2026-11-02/amd-d/job/run/` (marker `AMD-D-DONE`).
- **Both pass** (landed later on 2026-11-02): an AMD Radeon RX 5600 XT (RADV NAVI10, Mesa 26.2.5)
  has shaderInt64 and runs the spike self-test (`selftest ok`, dam-torus ledger and mirror ok) and
  D's small-world agreement (300 ticks: books close, mirror is the device, no short units;
  `runs/gpu-water-d-2026-11-02/amd*/job/run/`).
