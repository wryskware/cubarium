---
design_status: exploration
date: 2026-10-20
decision_refs: []
---

> Later: sleeping water is enabled by default since `1482711f`; see water.md for current defaults.

# PIPES: open water moves by virtual pipes (2026-10-20)

Wrysk, 2026-10-20, after the seed-1 hill crop (a 10 L/s stream standing 1–2 voxels deep):
"yes option 1 pipes. i do think theres some value is surface physics, but we dont need to
actually simulate that; shader effects which make lakes look less like mirrors would be fine,
and its not a high priority". Option 1 as put to him: every face between neighbouring columns
carries a flow that keeps moving and carries more the deeper the water is; a few-centimetre
stream running quickly down the hill, the slope drying except real hollows, lakes still level;
caves keep the old rule. Not wave physics. Background: Astra's review
(`design/7_Research/astra-water-flow-review-2026-10-20.md`, option B's local-inertial variant)
and the WATER-DEPTH diagnosis (`art/gen/runs/water-depth-2026-10-20/`).

Code: the rule `crates/cubarium-rules/src/water/pipes.rs`; the host
`crates/cubarium-voxel/src/water.rs` (`exchange_run`, `pipes_phase`, `PipeFlow`,
`spring_substep`, `emerge_pool`, `core_pump`); knobs `Config::pipes`
(`crates/cubarium-voxel/src/config.rs`, `Pipes`) with registry rows in `world_rows.rs`.

## State

- Per column, its **sky-open void run** (floor `b` = `VoidRuns::sky_floor`). Its **supported
  stack**: from `b` up, the full cells, then the first cell that is not full; surface
  `η = s + free[s]`. Water above `s` (a shower, a lip's falling water) is detached: it falls.
- Per face, a **discharge per metre of face** `q`, m²/s, positive to `+x` / `+z`:
  `World::pipe_flow.x[col]` (face to the `+x` neighbour, wrapping) and `.z[col]` (to `+z`),
  plus the last step's fastest `|u| + sqrt(gh)` for the next step's Courant bound. **Saved**:
  world snapshot SCHEMA 27 (26 was CORE-SEASON on main); old saves are refused.

## One pipe step (`pipes.rs` `face`, `step`)

Sill `z_f = max(b_a, b_b)`; surfaces clamped `η' = max(η, z_f)` (water below a sill does not
see the face; a free overfall sees the sill, not the pool far below); flow depth
`h_f = max(η'_a, η'_b) − z_f`, less the upstream floor's retention when the flow runs off that
floor; a face whose flow depth so taken is no more than the **held film** `film_hold_m`
carries nothing (surface tension pins it; PIPES-SLEEP); slope `S = (η'_a − η'_b)/Δx`, zero
inside `free_flow_deadband`. Then Bates, Horritt &
Fewtrell 2010 with friction semi-implicit, so it never reverses a flow:

```text
q ← (q + g h_f Δt S) / (1 + g Δt n² |q| / h_f^(7/3) + d(h_f) Δt)
```

- `n`: Manning over the sill's floor, rock/bedrock 0.035, soil 0.03 (Chow 1959 table 5-6;
  Engman 1986).
- `d(h)`: momentum damping, 1 s⁻¹ at 5 cm of flow depth and over, in proportion below
  (`damping_per_s`, `damping_depth_m`). Without it a 1 m dam on 1 m cells sloshed for
  minutes; uniform, it held a draining 2 cm film to a fifth of its Manning flow, so it
  fades where friction already rules (streams, films).
- θ-centring (de Almeida 2012) is a knob at 1 (off): below 1 it held back faces that run alone
  (a sill, the second of two outlets). A Froude cap is a knob at 0 (off).
- **Only water above the sill crosses**: the column the flow leaves must stand above `z_f`,
  and one step takes no more than it holds there (stops momentum draining a bowl below its
  sill).

**Continuity, positivity.** A face's `q Δx Δt` is debited upstream and credited downstream,
the same number on both sides. A column whose outflows in one step exceed its water over the
retention depth has every outflow scaled by one factor `λ = avail/out` (the limiter), and the
scaled `q` is what the face keeps. Water reaching a column whose surface stands below the sill
enters **at the sill row** (a lip) and falls from there.

**Retention** (WATER-FILM, merged): rock 2 mm, soil 4 mm of each column's water is dead
storage: it is excluded from `avail` and from the flow depth of water running off its own
floor; water rising over a sill leaves its film in the sill column, as that column's dead
storage.

**Lakes at rest** have `S = 0` on every face, so `q` stays exactly 0 whatever the floor does
(the slope is built from surfaces only): well-balanced.

**Steps.** Each hydraulic substep (`water_dt / water_substeps`, 12.5 ms live) takes
`ceil(Δt (|u| + sqrt(g h_max)) / (cfl Δx))` pipe steps, `cfl` 0.7, at most `max_steps` 16, over
the last step's fastest face and the deepest active column (one step on the live world's
lakes and streams at 0.125 m cells).

## Determinism, parallelism, sleep

Four passes per pipe step, a barrier between each (scan → faces → limiter → apply). Each
column computes its two owned faces from its own and neighbours' scans, its limiter from its
four faces, and writes only its own cells and its own two faces. So the pooled driver equals
the serial one **to the bit** (`tests/pipes.rs`). The local exchange's own serial/parallel rule
is unchanged; it now skips every face whose two cells are both sky-open (`Field::sky`).

Sleeping (`SleepPass`): a sleeping column takes part only when looked at (`heads`) or when a
neighbour's face is computed because that neighbour is awake; any transfer marks
`gave`/`took`/`woke`. A face with `q ≠ 0` always moves water (the limiter writes `λq`, zero
when there is nothing to move), so **a column moving no water has quiet faces**: the existing
rest rule (no transfer for `rest_substeps`) is "volume and face flow quiet". Faces between two
sleepers are reset to 0, which they already were.

**LAKE-SLEEP (2026-10-21).** That rule left the terrarium's lakes awake: the creek's water
crosses the whole lake to its floor drain, so every lake column moves 1e-6..1e-5 cells a
substep over faces micrometres out of level (wide world, seed 1, 15 sim min: median face
difference 3e-5 cells, median speed 0.3 mm/s; evaporation and the lake drain uniform to 1e-8;
~6 % of wet column-substeps asleep). Now a face within `water_sleep.still_head_cells` (1e-4)
and `still_speed_m_per_s` (1 mm/s) is **still**: its water moves but marks nothing, so a
column with only still faces rests; a sleeper wakes only past `wake_factor` (2) times those.
Asleep sky-open columns joined under water form **pools** that share every change reaching
them (`pool_wake_cells` 0.01: a member off its pool's mean by more wakes and keeps it; so does
one drawn to its retention and held film, or one standing off a neighbour outside the pool
over a conducting face, so a pool risen over a dry sill spills). A sleeper the exchange does
not look at takes no part in the pipes. Result there: 78 % asleep, the lake's face
differences as awake; the water step about a sixth faster than awake (loaded desktop). The
sleep switch stayed off by default in that experiment. All four knobs at zero: the rule above.
The current default still head is `4e-4` cells (0.05 mm on 0.125 m voxels). With a wake
factor of 2, the corresponding wake head is `8e-4` cells (0.1 mm).

## Caves keep the local exchange; where they meet

Water under a roof (any row below a column's sky floor) keeps the head-driven local exchange
with its confined drive, displacement and stack caps, unchanged. The two meet at the cell:
the sky-open stack of a column is the pipes', its roofed rows the exchange's, and a face is
the exchange's unless both of its cells are sky-open. **Order inside the substep**: fall →
pipes → local exchange. The pipes read stacks the fall just closed; reading them after the
exchange let a cave mouth's draw leave a 1e-10 gap at a shaft's foot, and the stack walk then
saw the whole shaft as falling water (a shaft over a cave never levelled). Nothing is
delivered twice: the exchange makes no offer across a pipe face, and the pipes never touch a
roofed row. Its downward offer still moves lip water down a cell, as the fall does.

## The spring

With the pipes on, the spring — the aquifer's head-driven seep, the stream (re-entry), and the
Core's pump and reservoir seep (CORE-SEASON) — is delivered **every substep**, a substep's
share at that substep's head, before the pipes run. Over standing water it is spread evenly
over its **pool**: the spring column and the standing water joined to it over submerged faces,
nearest first, up to `spring_pool_columns` (9), each share at its own column's surface. A dry
or roofed spring takes it at the cell (`emerge`). The tick's stream rate is read back from what
the substeps placed.

## What changed in how things look

Only the water's depth and speed: streams thinner and faster where steep, a slope's last
water drains as a thinning film over its retention, a filling body levels as a damped flow
(seconds on 1 m test cells) instead of a relaxation. No renderer change.

## Open

- Caves: a long sealed flooded tunnel still holds unequal shafts under the exchange
  (`water_physics.rs`, ignored; Astra finding 2).
- The creek sizing formula (`channel_capacity_m3_per_s`, branch `creek`) was fitted to the old
  exchange's capacity and is stale under the pipes.
- ~~Films on slopes thin without end above the retention depth~~ (PIPES-SLEEP, 2026-10-20):
  a face whose conducting depth is at most `film_hold_m` (0.5 mm, a working value) carries
  nothing, and a face with no head drive whose `|q|` has decayed to `pipes.stop_m2_per_s`
  (1e-6 m²/s) stops; a drained slope keeps at most the held film over its retention and
  sleeps. On PIPES-TESTS-2's stepped slope, 18 of 20 wet columns sleep a minute after the
  feed stops (0.2 before).
