# cubarium host — command contract

The host owns the clock, output sinks, development scenes, and ecosystem loops.
Surface geometry uses `cubarium-surface`, CPU pixels use `cubarium-render`, and
the voxel presenter owns its projection with GPU output through `cubarium-gpu`.
The M1 geometry fixtures remain an explicit development mode (`demo`); `run`
hosts the persistent M2 world and `voxel` hosts the voxel ecosystem. `voxel`
defaults to the CPU-rendered `web` sink; GPU output requires `--sink gpu`.

## Command

```
cubarium demo [--scene body|vertex|patch|all] [--sink preview|shim|png|web]
              [--seconds N] [--seed N] [--addr 127.0.0.1:7392]
              [--out captures/] [--every N] [--scale N] [--fps N]
```

| Option | Default | Meaning |
| --- | --- | --- |
| `--scene` | `all` | Which fixture(s) to run |
| `--sink` | `preview` | Where frames go (`preview`, `shim`, `png`, `web`) |
| `--seconds` | `0` (until closed) | Stop after this much wall time; required for `png` |
| `--seed` | `1` | Seed for the fixture's own deterministic PRNG (SplitMix64) |
| `--addr` | `127.0.0.1:7392` | Shim daemon address for `--sink shim` |
| `--out` | `captures` | Directory for PNG captures |
| `--every` | `30` | With `png`, save one capture every N rendered frames |
| `--scale` | `4` | Preview window pixel scale |
| `--fps` | `60` | Render and output rate, 1–240 (the simulation stays at 20 Hz) |
| `--web-port` | `7393` | Port for the `web` sink |

Exit code 0 on clean stop, nonzero with a message on a fatal error (window
creation failure, unwritable capture directory). Losing the shim is not fatal.

## Clock

Simulation ticks at a fixed 20 Hz (`dt = 0.05 s`, integer tick counter);
rendering at `--fps` (default 60). Between ticks the presenter interpolates
each organism along the path it traveled in the last tick (its `moved`
segments, which already carry faces), so 60 fps output shows continuous motion
from a 20 Hz world; fields are not interpolated. Real time drives both from one monotonic clock. If the host
stalls, run at most four catch-up ticks, then service owed frames and log the lag
once per second at most. Sleeping between frames must not busy-wait. Ticks are
never fast-forwarded after a suspend: on resume the clock re-bases and reports
the pause. Rendering shows the state of the last completed tick (render views are
cloned snapshots of scene state, never a live reference). Each rendered frame
carries the interpolation fraction `f = (time since the last completed tick) /
dt`, clamped into `[0, 1)`; the presenter draws each body that fraction along
the last tick's path by arc length, so `f = 0` is where the tick began and
`f → 1` approaches where it ended. The image therefore lags the simulation by
one tick and never extrapolates.

## Sinks

`FrameSink::submit(&Frame)` consumes an encoded frame. Sinks:

- `preview`: a `minifb` window on the main thread. Layout at scale `s`: the
  unfolded net on the left (Top above Front; Left, Front, Right, Back in a row,
  each 64·s square, 1-pixel dark separators between faces) and a rotatable cube on
  the right (square viewport 256·s). The cube is ray-cast in software per
  viewport pixel against the unit cube `[-1,1]^3` with the bottom open (rays that
  hit only the -Y plane show background); the hit face and `(u,v)` come from the
  inverse of the `cubarium_surface::face_frame` embedding, sampled nearest-pixel
  from the same encoded frame bytes the shim receives. Mouse drag rotates (yaw
  about +Y, pitch clamped to ±85°); the initial view is from slightly above the
  Front/Right corner. Keys: `n`/`c` toggle net/cube, `s` writes a capture PNG,
  `q`/Escape quits. No labels, grids, or overlays inside the face images; the
  optional face letters draw only in the separators and only while `l` is held.
- `shim`: a worker thread owning a `cube_proto::CubeClient` and a newest-frame
  mailbox (`Mutex<Option<Frame>>` + `Condvar`); `submit` replaces the mailbox
  frame and never blocks on the socket. On send error: log once, back off
  100 ms doubling to 5 s, reconnect, keep the newest frame. The simulation loop
  never waits on this thread.
- `web`: a local HTTP server on `127.0.0.1:<web-port>` serving a viewer page
  at `/` and the newest encoded frame at `/frame` (8-byte little-endian
  **render sequence** — how many frames the host has encoded, *not* the world's
  tick — followed by the 61,440 frame bytes, `Cache-Control: no-store`). The
  page maps the five faces onto a rotatable cube (bottom black) using exactly
  the `face_frame` orientation table, shows the flat net beside it, and polls
  `/frame` every animation frame. It exists so the world can be watched and
  screenshotted without the cube. Same newest-frame mailbox as the shim sink.
  Two more routes describe the host and never change it: `/note` is the HUD's
  fixed line (the `run` loop puts `--speed` there) and `/status` is JSON —
  `{"world_tick", "render_seq", "frames_served", "source": {"pid",
  "state_dir", "build_id", "sink", "resumed_from", "start_tick", "speed"}}` —
  polled by the page about twice a second for the HUD's world tick and source
  line. A viewer can read; it has no way to write.
- `png`: writes `frame_NNNNNN.png` of the net layout at scale 1 (Top above
  Front; Left, Front, Right, Back in a row; black elsewhere), every `--every`
  frames, plus `final.png` on exit.

Frames reaching pixel sinks are the identical `Frame` bytes produced by one
`Canvas::encode` per rendered frame. GPU sinks render world views directly.

## Scenes

All scenes are deterministic given `--seed`; wall time never enters scene state.

- `body`: one asymmetric body (core lobe radius 1.6 at the origin, head lobe
  radius 1.0 at `(+2.4, 0)`, side lobe radius 0.9 at `(-1.4, +1.3)`) moving at
  4 px/s with heading that turns by a slowly varying rate (Ornstein–Uhlenbeck on
  turn rate, from the seeded PRNG) so that over minutes it crosses every seam and
  reflects off the rim. Color: hue 0 of the M2 body ramp (`#FF2AFC`). A trail of
  at most 160 segments, 8 s maximum age, at the body color × 0.25. The heading
  is transported by `Travel::map` every tick, and the body is interpolated along
  that tick's `Travel::segments` between frames.
- `vertex`: four static copies of the same body anchored 2.5 px diagonally
  inside each top vertex on the Top face (`(2.5, 2.5)`, `(61.5, 2.5)`,
  `(61.5, 61.5)`, `(2.5, 61.5)`), headings rotating at 0.25 turn/min, and one
  more body straddling the Front/Right seam at Front `(63.2, 40)`. This is the
  ownership-discontinuity fixture for visual review.
- `patch`: a scalar field with diffusion rate 0.15 per tick, decay 0.5 %/tick,
  and a deposit of amount 40, radius 10 every 12 s cycling through four centers:
  Front `(60, 32)` (Front/Right seam), Right `(50, 3)` (Right/Top twisted seam),
  Back `(61, 3)` (Back/Top/Left vertex region), Front `(20, 61)` (rim clipping).
  Rendered with the M2 substrate ramp at scale 6 (`#1E2798` → `#42C5F8` by
  `min(value/6, 1)`, filter on), over the same uniform floor as `run`.
- `all`: patch, then body trail, then bodies, in that draw order.

Every fixture draws over the M2 night floor (`#12093A` at 0.12 brightness on
every pixel) and uses the palette of `design/appearance.md` "Palette", so a
fixture capture and the world share one look.

## Verification the host must ship

- An integration test that starts a local UDP receiver, drives the shim sink,
  decodes datagrams with `cube_proto::decode`, and asserts the payload equals the
  encoded `Frame` bytes for several frames (sequence numbers increasing).
- A test that the png sink's net layout places face `(x, y)` pixels at the
  documented offsets.
- A test that the cube ray-caster's face/`(u,v)` inversion round-trips
  `face_frame` embeddings for pixel centers of every face.
- `cubarium demo --scene all --sink png --seconds 20` produces captures with
  nonzero pixels on more than one face; the orchestrator reviews them visually.

## M2 addition — `run`

```
cubarium run [--config world.toml] [--state state/] [--sink preview|shim|png|web|gpu|none]
             [--speed N] [--seconds N] [--seed N] [--fresh] [--require-resume]
             [--telemetry FILE] [--addr ..] [--out ..] [--every N] [--scale N]
             [--fps N] [--web-port N] [--mirror-web] [--care]
```

| Option | Default | Meaning |
| --- | --- | --- |
| `--config` | built-in defaults | TOML `WorldConfig` (missing fields take defaults; unknown fields are errors) |
| `--state` | `state` | Directory for snapshots and the journal |
| `--sink` | `preview` | As for `demo`, plus `gpu` for GPU rendering and `none` for simulation without rendering |
| `--speed` | `1` | Simulated seconds per wall second; `0` means as fast as possible (headless only) |
| `--seconds` | `0` | Stop after this much *simulated* time (0 = until closed; required for `png`) |
| `--seed` | from config | Overrides `config.seed` when creating a fresh world |
| `--fresh` | off | Create a new world. Refused when `--state` already holds snapshots, an interrupted snapshot write, or a non-empty `care.jsonl` |
| `--require-resume` | off | Refuse to start unless an existing snapshot loads |
| `--telemetry` | `<state>/telemetry.jsonl` | JSON-lines telemetry file (appended) |
| `--fields` | `<state>/fields.jsonl` | Field dump file, written only when `capacity.field_dump_seconds > 0` |
| `--events` | `<state>/events.jsonl` | Life-event log (births, deaths), written only when `capacity.event_log` is true |
| `--fps` | `60` | Render and output rate, 1–240, as for `demo` |
| `--web-port` | `7393` | Port for the `web` sink and for `--mirror-web` |
| `--mirror-web` | off | Also serve the loopback viewer on `--web-port` while `--sink` keeps running |
| `--care` | off | Offer the optional feed / rain / clean interaction on the viewer. Needs `--sink web` or `--mirror-web` |

`--mirror-web` is one world watched twice, not two worlds: the loop still steps
one `World`, observes it once, draws once and calls `Canvas::encode` once per
rendered frame, and a fan-out sink hands that one `Frame` to the chosen sink
*and* to the viewer. Each submitted frame has identical pixels in both paths;
transport and display timing can still show different instants. It is valid with
`--sink shim`, `preview` and `png`; it is refused with
`--sink none` (nothing is rendered to mirror) and with `--sink web` (already the
viewer). Without the flag every byte of the run is unchanged. The mirrored
viewer's `/status` names the world's tick and the host behind it (pid, state
directory, build id, sink, resumed snapshot, start tick, speed), which is how a
reviewer with several tabs open tells which world a tab is showing.

Startup: acquire an exclusive OS advisory lock on `<state>/.lock` (`flock(2)`,
held for the whole run, released only after the checkpoint worker has stopped,
never unlinked or replaced) — a second launcher into the same directory gets a
refusal naming it. Then, unless `--fresh`, load the newest valid snapshot in
`--state`, trying older ones on failure and logging each reason. A directory
holding snapshot files none of which load is an **error**, not a silent new
world; only an empty directory becomes one. `--fresh` is refused outright in a
directory that already holds a world, because the snapshot pruner ranks by tick
with no notion of world identity and would delete the new world's checkpoints in
favour of an older world's higher ticks. The loaded world's config wins over
`--config` except for `capacity` and `weather.moving`, which are operational and
may change.

## Care (optional)

`--care` adds three bounded gestures to the viewer — scatter food, shower, clean
up litter — behind a `<details>` panel that is closed by default. The ambient
image is unchanged: the target marker is drawn on an overlay canvas, never into
the frame bytes, and every acknowledgement the page shows comes from the world's
own receipt rather than from looking at the picture. With no input at all the
world executes exactly the operations it always did, in the same order, with no
new RNG draws.

What makes it safe to interrupt a persistent world:

- **Admission commits at a held boundary.** A request is validated on the HTTP
  thread and queued; the simulation owner drains that queue at a boundary with
  exactly `B` completed ticks, assigns a contiguous sequence number and
  `apply_after_tick = B`, and **stops advancing** until the record is `fsync`ed
  into `<state>/care.jsonl`. Only then is it applied, and only then does the
  client get its `202`. Rendering, `/frame`, `/status` and `/care/status` keep
  serving throughout; `/care/status` reports `holding_at`. A slow disk stalls the
  world for a moment instead of moving the command to a tick no replay could
  reconstruct.
- **A failed write is never read as "it did not happen".** After an uncertain
  append or `fsync` the world holds at that boundary, care is refused, nothing
  further is appended, and the only way out is a clean stop — which writes the
  final snapshot at exactly that tick. Restarting replays whatever survived, at
  its own boundary.
- **Recovery does not depend on the flag.** An existing `care.jsonl` is verified
  and replayed whether or not `--care` is given; the flag only decides whether
  anything *new* may be accepted.
- **Everything is bounded.** Four outstanding commands, eight deep intake, 64
  client identities, 64 retained receipts, a 4 KiB request body, per-kind
  cooldowns in simulated time (feed 30 s, rain 60 s, clean 30 s), and a hard
  4 MiB journal. At the journal's bound care is refused with `503` and autonomous
  life carries on.
- **Loopback only, and not by accident.** `POST /care/register` and `POST /care`
  require `X-Cubarium-Care: 1` (which a cross-origin page cannot send without a
  preflight this server never answers), `Content-Type: application/json`, a
  loopback `Host` naming the bound port, and an exactly matching `http` `Origin`
  when one is sent. No CORS header is ever returned, and any mutation through
  `GET` is `405`. Identities are issued by the server and embed the run's epoch,
  so a restart retires every earlier one.

A shared run with the cube, the browser and care, resuming the existing world:

```
cubarium run --art assets/atelier --sink shim --mirror-web --web-port 7393 \
             --state state --speed 1 --fps 60 --care
```

Loop: the same clock as `demo`, with `World::step` per tick and `render_view`
→ canvas per frame. `--speed N > 1` runs N ticks per wall tick; `--speed 0`
loops without sleeping and without rendering. Every `checkpoint_seconds` of
simulated time and on clean shutdown, a snapshot is written by a worker thread
(atomic temp-file + rename + directory fsync, keep the newest 8, never remove
the newest valid one, disk errors logged without stopping the world). Telemetry
samples are appended every `telemetry_seconds`. Ctrl-C triggers a clean
shutdown with a final snapshot.

Presentation (`design/m2-world-spec.md` "Presentation", colored by
`design/appearance.md` "Palette"): a uniform floor of `#12093A` at 0.12
brightness added to every pixel; the producer substrate over it, ramped
`#1E2798` → `#42C5F8` by `min(P/P_max, 1)` in linear light and scaled by the
same fraction, with the seam-aware filter; detritus flecks in `#510B6D`; bodies
from the view's lobes with hue mapped to the `#FF2AFC` → `#42C6FF` ramp,
brightness by mode, a `#FF9B50` flash on the core lobe while feeding, juvenile
bodies scaled by the view flag, short trails (12 segments, 3 s) at the body
color × 0.25. Between ticks each body is interpolated along its `moved` path.
Nothing else on the ambient image.

Required verification: a headless `run --sink none --speed 0 --seconds 600`
completes with nonzero population and a mass residual below `1e-6`; two runs
with the same seed produce identical telemetry hashes; a run interrupted by
`--seconds 120`, then resumed from its snapshot for 120 more seconds, matches
an uninterrupted 240-second run's state hash exactly; a corrupted newest
snapshot (flipped byte) is skipped and the previous one loads; the PNG sink
shows substrate and bodies.
