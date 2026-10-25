---
design_status: exploration
last_reviewed: 2026-10-23
decision_refs: []
---

# Wrap both ways: square worlds on a torus (WRAP-PLAN)

WRAP-PLAN is the plan the WRAP-* packages are cut from. It is a plan and a recommendation. It
decides nothing that is Wrysk's: §6 holds four look and gameplay questions, each with options and a
suggestion, to bring to him one at a time.

Paths are shortened: `voxel/` means `crates/cubarium-voxel/src/`, `rules/` means
`crates/cubarium-rules/src/`, `fauna/` means `crates/cubarium-voxel-fauna/src/`, `flora/` means
`crates/cubarium-voxel-flora/src/`, `colony/` means `crates/cubarium-voxel-colony/src/`, `sim/` means
`crates/cubarium-voxel-sim/src/`, `session/` means `crates/cubarium-session/src/`, `gpu/` means
`crates/cubarium/src/sink/gpu/`, `app-voxel/` means `crates/cubarium/src/voxel/`, `core/` means
`crates/cubarium-gpu/src/wgpu_backend/` and `shaders/` means `crates/cubarium-gpu/shaders/`. Line numbers
are main at `2c1f8513`.

## His call (2026-10-23)

- "we still do the ring world even zoomed out. thats fine, but we should make it so that 512sq worlds
  a wrapped at both sides."
- Told that every world wraps only in x today, that z (depth) has a front and a back wall, and that
  UNWRAP (`design/colony-p1-plan-2026-10-21.md` §4) went the other way: **"yeah wrap both ways, go
  with A"**.
- So square worlds become a torus (x and z wrap). The strip, today's ring with its back wall, stays
  exactly as it is. UNWRAP is superseded.
- **Q1 answered (2026-10-23).** Asked whether square worlds are free-camera only for now, with an automatic ambient
  camera (drone sweeps, framing interesting moments) planned next: **"square can be free only, sure"**. So a torus world
  has no fixed view. WRAP-RENDER builds no fixed-view cut, and on a torus the generator drops the fixed view's
  visibility pass (hollows keep only the sky-connected rule, §4.2). The automatic ambient camera is its own later
  package.
- **Q2 answered (2026-10-23).** On the tilted profile meeting itself at the z seam: "i mean i guess A is fine as one
  map type. i think we will want to have B and the massif/crater types made available at some point soon too. we could
  also get more exotic types." So the scarp (A) is today's generator on a torus. The ridge (B), the massif and the
  crater follow soon as their own map types. For bigger worlds (1024²) he wants more experimental generators: "a coarse
  wavefunction collapse builder which then does the erosion. or just a fractal based terrain generator ... maybe theres
  more than one valley or a single ridge, or multiple bodies of water".
- **The horizon (2026-10-23).** Asked what zooming out toward the horizon shows (today: copy after copy under a haze that
  stops at about half strength), with options A distance haze to the sky colour at about one world-width, B the world
  curving into a sphere when zoomed out, C A now and B later: **"i think if we do C, maybe we just have spherical worlds
  when we do part B.."** So distance haze ships now on torus worlds. The curve is not a bend over the torus: when it comes,
  it is spherical worlds (his leaning, "maybe").
- **The scarp map is test-only (2026-10-23, after the 512² stills).** "honestly i hate the scarf map. the flat backs to
  the hills is what gets me, along with the linear "lake" perpendicular to it. not shippable. potentially okay to keep
  using for testing. … what if we just ask astra and sol worker threads to work on the new terrain generator(s). scarf
  itself isnt a bad idea i think as a map type, but this one doesnt feel at all organic." So today's rolled-profile
  scarp stays for tests only. New organic generators (an organic scarp among them) are designed by Astra and built by
  Sol workers: `design/7_Research/astra-terrain-generators-2026-10-23.md`.

## What's on main today

- **Every world is a ring.** `Config::width` says "`x` wraps" and `Config::depth` says "Front
  (`z = 0`) and back are no-flow walls" (`voxel/config.rs:11-16`). `Config::index` wraps x and
  requires `z < depth` (`voxel/config.rs:505-511`).
- **512² is not on main.** The app's catalog (`game/data/catalog.json`) tops out at `wide`
  (640 × 128 × 96). LIVE-512's `w512` preset (512 × 128 × 512 on the wide terrarium's config) is on
  branch `live-512` (`ebe08fea`), not merged. So a 512² world today is the strip generator laid on a
  square: lake at `z = 0`, crest at the back.
- **SC2's map types are not on main.** Plateau, massif and crater are on `sc2-study` (`fb652cf0`,
  `[world.landform.map] kind`, `Map`/`MapKind` in `voxel/terrarium.rs`).
- **There is no shared wrap helper.** The x wrap is open-coded about 850 times, through several
  local helpers:
  - `voxel/world.rs:377` `wrap_x`;
  - `fauna/body.rs:4589` `wrap_x`;
  - `fauna/pose.rs:80-90` `wrapped_delta` (237 call lines in fauna);
  - `colony/route.rs:117-125` `wrapped`;
  - `app-voxel/figure.rs:1545` `ring_delta`;
  - a `ring_m: f64` parameter threaded through 185 lines of colony, fauna, flora, sim, session and
    observatory.
- **Tests pin the ring.**
  - `app-voxel/patches.rs:191-198` `the_ring_wraps_in_x_only` ("depth does not wrap").
  - `crates/cubarium/tests/voxel_models.rs:344-348` and `:922`: cells clipped at the back wall.
  - Both stay as ring tests. Each gets a torus twin.

## 1. The topology API

### 1.1 The flag: where it lives and how it is saved

- **`Topology` enum** in `voxel/config.rs`:

  ```rust
  #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum Topology {
      #[default]
      Ring,  // x wraps, z has a front and a back wall
      Torus, // x and z wrap
  }
  ```

  - It goes on `Config` as `pub topology: Topology`, in TOML as `[world] topology = "torus"`.
  - It has a registry row (a choice row, provenance "decision", Wrysk 2026-10-23), and
    `design/parameters.md` is regenerated.
  - An enum rather than a bool, so that a later bounded world (UNWRAP's idea) is one more variant,
    not a second flag.
- **Who sets it.** The flag is explicit. It is never inferred from `width == depth`.
  - The app's size presets choose it: a square preset says `torus`, the strips say nothing (ring).
  - What a custom size gets is §6 Q3.
- **Saves.** These follow memory "save rules".
  - The config is saved as a named-field CBOR document (`voxel/savedoc.rs:1-27`). A save without the
    field loads at the default, `Ring`, which is what every existing save is. The meaning doesn't
    change, so there is no `SCHEMA` bump (`voxel/snapshot.rs:69`, 29) and no converter.
  - No positional layout changes. Every per-column array is already `width × depth`. The pipes' `qz`
    already has a slot for the last row's `+z` face (`rules/water/pipes.rs:263-264`, `plane` long),
    which is 0 on a ring and becomes the seam face on a torus.
  - The plain-language effect: a 512² world saved before this lands stays a ring when loaded. The
    save size doesn't change.
- **Validation** (`Config::validate`, `voxel/config.rs:439-497`):
  - A torus needs `depth ≥` the largest neighbourhood any layer walks, so that a span never laps
    itself. WRAP-CORE measures this and states the bound; 32 is a placeholder.
  - `width ≥ 4` already holds for the route splice (`fauna/route_splice.rs:81`).
- **Caches keyed by shape** gain the topology in their key, so a ring graph is never reused on a
  torus:
  - the route graph (`fauna/route_splice.rs:81,253,329`);
  - the scent field (`fauna/scent.rs:132`);
  - the live grid (`fauna/live_grid.rs:442,480`);
  - the sky memo (`voxel/world.rs:823-829`).

### 1.2 The helpers every layer uses

The base types live in `rules/` (new `rules/wrap.rs`): it is the lowest crate, `no_std`, and below
`cubarium-voxel` (`rules/lib.rs`). `cubarium-voxel` re-exports them. `cubarium-gpu` depends on no sim
crate, so it gets a plain `wrap_z: bool` in its world dimensions (§3).

```rust
/// Cells. Copy, no allocation, no_std.
pub struct Wrap { pub width: u32, pub depth: u32, pub wrap_z: bool }

impl Wrap {
    fn x(self, x: i64) -> u32;                          // always wraps (branchy fast path, as fauna/body.rs:4589)
    fn z(self, z: i64) -> Option<u32>;                  // torus: wraps; ring: None outside 0..depth
    fn col(self, x: i64, z: i64) -> Option<(u32, u32)>; // both at once
    fn step(self, x: u32, z: u32, dx: i64, dz: i64) -> Option<(u32, u32)>;
    fn dx(self, from: i64, to: i64) -> i64;             // shortest way round the x ring
    fn dz(self, from: i64, to: i64) -> i64;             // shortest way on a torus; to - from on a ring
    fn neighbours4(self, col: usize) -> [usize; 4];     // -x, +x, -z, +z; NONE past a ring's z end
    fn z_span(self, z: u32, r: u32) -> Span;            // z - r ..= z + r, clipped on a ring, wrapped on a torus,
                                                        // one whole-axis span when 2r + 1 >= depth (never laps itself)
    fn x_span(self, x: u32, r: u32) -> Span;
}

/// Metres: what `ring_m: f64` is today, with a z twin. A period of 0 means "does not wrap",
/// the convention `wrapped_delta` already has (fauna/pose.rs:84).
pub struct WrapM { pub x_m: f64, pub z_m: f64 }

impl WrapM {
    fn delta(self, from: (f64, f64), to: (f64, f64)) -> (f64, f64); // (dx, dz), shortest
    fn dist2(self, a: (f64, f64), b: (f64, f64)) -> f64;
    fn canon(self, x: f64, z: f64) -> Option<(f64, f64)>;            // into the first lap; None off a ring's z ends
}

/// A canonical interval on one axis: a start in 0..n and a length 1..=n. On a wrapping axis it
/// may cross the seam and is still one interval; on a bounded axis start + len <= n.
pub struct Span { pub start: u32, pub len: u32 }
// contains(v), overlaps(other), union, iter() -> canonical values in order from start.

/// A box that may cross either seam: the shape every region in the sim and the app uses.
pub struct Region { pub x: Span, pub y: (u32, u32), pub z: Span }
// contains(x, y, z), overlaps, for_each_col (at most two runs per axis, so at most four rectangles).
```

On `Config`:

- `wrap() -> Wrap` and `wrap_m() -> WrapM`.
- `index_at(x: i64, y: u32, z: i64) -> Option<usize>`, for a neighbour step. `index(x, y, z: u32)`
  stays as it is: z stays `u32`, so no caller can wrap z silently.
- `Region` replaces the local box shapes:
  - the sky cone's `(x0, x1, z0, z1, top)` (`voxel/edit_log.rs:95-187`);
  - the colony's patch boxes (`colony/query.rs:141-154`);
  - the session's watch boxes (`session/watch.rs`);
  - the wet pockets' x-only arcs (`fauna/route_wet.rs:146-153,292-346`);
  - the drag payload (§2.6).
- **Laws** (property tests in WRAP-CORE): `dx(a, b) == -dx(b, a)` except at exactly half the
  period; `|dx| ≤ width/2`; `x(a + dx(a, b)) == x(b)`; the same for z on a torus; on a ring,
  `dz == to - from` and `z()` is the identity inside `0..depth`; `Span::iter` visits each value once.

### 1.3 How code that assumes z ends learns that it may not

The idioms are few, and each has one replacement. Where a type changes, the compiler finds the sites.

| Today | Becomes | How the sites are found |
| --- | --- | --- |
| `ring_m: f64` parameter, `wrapped_delta(fx, fz, tx, tz, ring_m)`, `route::wrapped(…, ring_m)` | `wrap: WrapM`, `wrap.delta(…)` | Type change: the compiler lists all 185 `ring_m` lines and the 269 delta call lines |
| `let z = site.z + dz; if z < 0 \|\| z >= depth { continue }` (the commonest, ~40 sites in flora alone) | `let Some(z) = wrap.z(z) else { continue }` | grep: `z[a-z0-9_]* < 0 \|\| …>= …depth` |
| `(z - r).max(0)..=(z + r).min(depth - 1)` (e.g. `fauna/live_grid.rs:589,609`, `voxel/edit_log.rs:126`, `fauna/route_l0.rs:473`) | `wrap.z_span(z, r).iter()` | grep: `min(depth - 1)`, `saturating_sub` |
| `if z > 0 { … z - 1 … }` / `if z + 1 < depth { … }` neighbour pairs (`voxel/water.rs:359-364`, `rules/water/mod.rs:135-136`, `rules/water/pipes.rs:512-520,573-577,724,750`, `voxel/erosion.rs:190-201`, `voxel/hollows.rs:434-450`, `fauna/flight.rs:1615-1618,1740-1743`, `fauna/route_ver.rs:167`) | `wrap.neighbours4(col)` / `wrap.step(…)` | grep: `z + 1 < `, `z > 0` |
| "Off the strip" rejections: `Pose::column` (`fauna/pose.rs:55-62`), `(0.0..depth).contains(&cz)` (`fauna/flight.rs:97,224,336,1522,1541`, `fauna/pack.rs:922`), `cz >= c.depth` (`fauna/edit.rs:1016`) | Canonicalise first (`wrap_m.canon`). On a torus nothing is off the world; a ring keeps its rejection | grep plus the fauna test suite |
| Body motion clamped at the z walls: "the strip's z ends are walls, not wraps" (`fauna/body.rs:3983-3994`) | Wrap `nz` like `nx` on a torus | Read by hand: one site, but hot |
| Rays that leave the world through a z end: sun march `voxel/world.rs:927`, ray fan `:881`, GPU sky `shaders/rcore_sky.wgsl:216,317`, bake `shaders/sky_bake.wgsl:53`, `core/sky_bake.rs:423`, sky cut `core/render_core/skycut.rs:1196` | On a torus the ray wraps and can leave only through the top. Every ray in the fan climbs (`voxel/world.rs:913-914`), so the march still ends | Read by hand: each is a design check (§2.4) |
| Front-to-back orders that start at `z = 0`: the fixed view's walk (`shaders/voxel.wgsl:6-14`), the shear projection (`app-voxel/project.rs:4-11`), the CPU presenter (`app-voxel/present.rs:640,663,941,998`) | An explicit cut `z0`; the order is `(z - z0).rem_euclid(depth)` | Read by hand: renderer (§3.2) |
| `for z in 0..depth` whole-world sweeps | Unchanged | None needed |

**A guard against regressions.** One test in `cubarium-voxel` greps the sim crates' sources for the
banned raw idioms (`>= …depth` beside a `z`, `z < 0`, `min(depth - 1)`) outside `rules/wrap.rs`, with a
short allowlist of reviewed lines. It is cheap, and it stops a new z wall arriving after the port.

**The aliasing hazard.** `index` is `(y·D + z)·W + x` (`voxel/config.rs:510`). A `z = depth` that slips
past a removed check reads the next row up, `(y + 1, 0)`, not a crash. `debug_assert!` catches it only
in debug builds, so every package's seam tests run in a debug build once.

## 2. The survey

### 2.1 Method and totals

- The counts are heuristic code lines (comments dropped; angle and phase `rem_euclid` dropped), over
  the voxel world's crates only. The 2D cube crates (`cubarium-core`, `-surface`, `-render`, `-search`)
  and `cubarium-webmodel` are out of scope. In `crates/cubarium` only `src/voxel`, `src/sink/gpu` and
  `tests/` count.
- **x-wrap sites** (each needs its z twin or a review): `rem_euclid`, `wrap_x`, `wrapped`, `wraps`,
  `ring_delta`, `ring_m`, `RING_M`, half-width tests.
- **z-end sites** (each assumes z ends): `z < 0`, `z >= depth`, `z + 1 < depth`, `z > 0`,
  `min(depth - 1)`, `(0..depth).contains`, `z == 0`, `back wall` / `far edge` / `front edge`, and the
  WGSL twins (`c.z < 0 || c.z >= D`).
- The patterns undercount. Water's x wrap, for one, hides in `Config::index` and `(x + w - 1) % w`
  (about 155 `% width` lines, many of them index decoding). Treat each count as a floor.

| Crate | x-wrap prod (lines / files) | z-end prod (lines / files) | Tests (x / z lines) | Package |
| --- | --- | --- | --- | --- |
| cubarium-voxel | 130 / 16 | 114 / 13 | 8 / 4 | CORE (world, water, edit_log), TERRAIN (generate, terrarium, landform_rows, hollows, erosion, tidy, walk, noise) |
| cubarium-rules | 2 / 1 | 8 / 2 | – | CORE |
| cubarium-voxel-fauna | 366 / 42 | 107 / 21 | 177 / 63 | FAUNA |
| cubarium-voxel-flora | 40 / 7 | 40 / 10 | 10 / 4 | FLORA |
| cubarium-voxel-colony | 82 / 16 | 6 / 5 | – / – | APP |
| cubarium-voxel-sim | 64 / 18 | 14 / 8 | 4 / 6 | FAUNA (habitat, arena, engagement), APP (edit, colony_start, mode_scenes) |
| cubarium-session | 14 / 5 | 5 / 3 | 2 / 1 | APP |
| cubarium-observatory | 47 / 1 | 0 | – | APP |
| cubarium `src/voxel` (CPU packer and presenter) | 41 / 13 | 22 / 6 | 1 / 1 | RENDER |
| cubarium `src/sink/gpu` (host, picks, camera) | 20 / 6 | 6 / 4 | 9 / 5 | RENDER (light, voxel, sunvis), APP (hosted picks, free_cam) |
| cubarium-gpu (Rust) | 29 / 14 | 19 / 9 | 10 / 14 | RENDER |
| cubarium-gpu (WGSL) | 106 / 19 | 62 / 17 | – | RENDER |
| cubarium-godot | 13 / 1 | 2 / 1 | 2 / – | APP (only if the D-0004 mesher is still built) |
| cubarium `tests/` | – | – | 13 / 10 | each layer's twin tests |
| **Total** | **≈ 954 / 159** | **≈ 405 / 99** | **≈ 237 / 106** | |

UNWRAP's survey had about 640 lines in about 175 files. This one is larger for three reasons: it adds
the z-end side, it counts the shaders, and it counts the `ring_m` and delta call lines. Most of those
lines are one-token edits once `WrapM` exists.

Below, **M** marks a mechanical port to a known pattern, and **D** marks a design question the
package decides and reports (look or gameplay questions go to Wrysk, §6).

### 2.2 Water: exchange, pipes, spill and fall, lake rest (WRAP-CORE)

- **M** Face neighbours:
  - `voxel/water.rs:346-366` `neighbours` (6 faces, z stops at the walls);
  - `voxel/water.rs:1492-1515` `neighbour_columns` (test twin);
  - the exchange's per-column table, read as `y·plane + nbr[col][k]` (`voxel/water.rs:1329`).
  - Built once from `Wrap::neighbours4`, so the hot loop doesn't change and costs nothing extra.
- **M** Rules: `rules/water/mod.rs:124-138` `Grid::neighbours` (`NONE` past a z wall). The Grid gets
  `wrap_z` and returns the seam column.
- **M/D** Virtual pipes: `rules/water/pipes.rs:497-525` (the `+z` face exists only `if z + 1 < depth`;
  `before`/`after` for the line fit at `:515-516`), the outflow limiter `:573-577`, and `:724,750`.
  - On a torus the last row's `+z` face is the seam face, between row `D-1` and row 0, held in `qz`'s
    existing slot.
  - D: the second-order line fit (`line(qz[c], before, after)`) must read across the seam too, or the
    seam face drops to first order and shows as a stripe in the flow. Port it with a wrap, and test
    that a translated world gives a translated flow.
- **M** Spill and fall: the "nearest wrapped face-adjacent void" spill search (`voxel/water.rs:3481-3483`)
  walks with `neighbours`, so it wraps once they do. The fall is vertical.
- **M** Bounds checks on an input cell (`voxel/water.rs:2865,3003,3126,3181,3268,3280,3292`, and `:3200`
  `z + 1 < c.depth`): `:3200` is a neighbour and is ported; the rest stay as input validation.
- **M** The lake rest (sleeping columns, `rules::water::sleep`): it wakes neighbours through the same
  table, so it wraps for free. The check is that a lake straddling the z seam goes to sleep and wakes
  on rain like any other.
- **D** The aquifer and springs (`spring_offset_fraction`, `spring_depth_fraction`,
  `voxel/config.rs:165-166`): placement fractions of the depth. On a torus they need a place, not a
  fraction toward the back. That is decided with terrain (§4).

### 2.3 World geometry and edits (WRAP-CORE)

- **M** `voxel/world.rs:493-786` column queries (`z >= c.depth` returns None/0). These are input
  validation, so they stay, and callers canonicalise.
- **M** `voxel/world.rs:2100,2476` edit validation: stays.
- **M** `voxel/edit_log.rs:95-187` `SkyCone`: the boxes become `Region`. `span` clamps
  `(b.2 - r).max(0)` and `(b.3 + r).min(depth - 1)` at `:126`, and the footprint and contains tests
  at `:161,184` wrap only x.
- **M** `voxel/hydrate.rs` (4 z lines, the rock founding's neighbour walks).

### 2.4 The sun march and sky visibility over a seam (WRAP-CORE CPU; WRAP-RENDER GPU)

- **D (reasoned here, and checked by tests)** `voxel/world.rs:802-940`. Today a ray "leaves the world
  at `y >= height` or at `z` outside `0..depth`". On a torus it wraps in z, as it already does in x,
  and leaves only through the top.
  - The march still ends: every ray climbs, and `limit = 8·height + 8·depth + 16` (`:918`) covers a
    30° ray's horizontal run of `height·√3`.
  - At 128 rows that run is about 222 voxels, under one 512 lap, so a ray never samples its own column
    twice.
  - **The effect:** cells near the old front and back lose the free sky they got by escaping through
    a wall. That is correct for a torus and doesn't touch rings.
- **M** `sky_rays_touch_in` (`voxel/world.rs:849-901`): its `pz < 0.0 || pz >= depth` skip at `:881`
  becomes a wrap. The cone's `footprint_meets` takes `Region`.
- **M** The sky memo is keyed by `(terrain_version, index)` (`:823-829`), which is fine, plus the
  topology (§1.1).
- GPU twins: §3.

### 2.5 Fauna (WRAP-FAUNA)

- **M (the bulk)** Delta and distance through `wrapped_delta` (237 call lines), plus local `dx > w/2`
  folds:
  - `fauna/body.rs:4051-4055`;
  - `fauna/encounter.rs` (30 x lines, 15 z lines);
  - `fauna/vigil.rs` (30 x lines);
  - `fauna/glider.rs` (38 / 4);
  - `fauna/hunt.rs` (23);
  - `fauna/step/act.rs` (19), `fauna/step/controllers.rs` (18 / 6), `fauna/step/births.rs` (10 / 3);
  - `fauna/light.rs` (15), `fauna/perception.rs` (12 / 2), `fauna/senses.rs` (10 / 11);
  - `fauna/pack.rs` (12 / 1), `fauna/tactics.rs`, `fauna/roam.rs`, `fauna/rhythm.rs`, `fauna/herding.rs`,
    `fauna/nurse.rs`, `fauna/calls.rs`, `fauna/observe_v3.rs`.
  - This is a `ring_m → WrapM` type change and a sweep.
- **M** Pose and motion:
  - `fauna/pose.rs:8,19-21,53-62` (z in `0..depth·v`);
  - `fauna/body.rs:3838,3903,3983-3994,4028-4038,4168,4369,4413,4514,4551,4623` (column lookups that
    wrap x and pass z through);
  - `fauna/body.rs:4894-4956` (reach spans, `span.min((width - 1)/2)`: the z twin needs the same
    no-lap guard, `Wrap::z_span`);
  - `fauna/body.rs:5309-5350` (the disc test in wrapped x, "z inside the strip").
- **M** Spatial grids:
  - `fauna/near.rs:71,87` (wall cells, `div_ceil` by `WALL_CELL`: the seam cell is partial);
  - `fauna/live_grid.rs:99,219,233,566-609,1016-1024,1143-1164`;
  - `fauna/nest_index.rs:235` (built with the depth in metres).
- **M/D Routes and pathfinding L0/L1/L2.**
  - L0 is the column grid and its faces: `fauna/route_l0.rs:179,189,473,695,713,780,1304,1383,1449`.
  - L1/L2 are the chunk versions and the splice: `fauna/route_ver.rs:30-37,157,167` (chunks across
    width and down depth) and `fauna/route_splice.rs:79-81,227,253,329`.
  - The graph's z edges across the seam are mechanical.
  - D: the chunk at the z seam is partial whenever `depth % CHUNK != 0`, as the x seam chunk already
    is. The splice's dirty-chunk logic must treat the two seam chunks as neighbours. Any route
    heuristic or cost bound on straight-line distance must use `WrapM::dist2`, or A* goes the long
    way round, which is admissible but slow.
  - The habitat route map (`sim/habitat.rs`, 15 / 3) goes with this.
- **M/D** Wet pockets: `fauna/route_wet.rs:146-153,261,292-346,386-393`. A pocket's extent is a
  minimal **x arc** today. On a torus it needs a z arc too (`Span` on both axes), and the "wide"
  threshold (`EXTENT_WIDE` at half the ring, `:292-295`) applies per axis.
- **M** Scent fields: `fauna/scent.rs:109,132,143,157,185` (diffusion neighbours, `nz >= d`).
- **M/D Flight.**
  - `fauna/flight.rs:72-76,97,224,336,403,496,714,1133,1442,1522,1541,1615-1618,1740-1743` (16 z lines).
  - Today fliers treat the z ends as walls: placement and flight boxes are rejected or clamped there.
  - On a torus they cross. D: anything that steers *away from* the walls (a margin) loses its reason
    and should go, not turn into a seam margin.
  - The glider's lip and foot search (`fauna/glider.rs:1695-1723,2128-2135,2229-2347`) reads faces'
    fronts and is ported.
- **M** Jumps and wading: `fauna/jump.rs:468` (`nz < 0 || nz >= depth`).
- **M** Edits and introductions: `fauna/edit.rs:259,288,421,573,1016`. On a torus, the "keep a
  footprint radius from the front and back" rule at `:288` drops.
- **D Dens and territories.** `fauna/pack.rs:886-922` and `fauna/den.rs` place and score dens with
  wrapped distance. They are mechanical, but on a 512² torus the home ranges have room in z that the
  strip never had. Check that territory spacing (one Veilhound pack per world, memory "population
  targets") reads as distance, not as an x interval.
- **M** Larva density per m² of floor (`fauna/larva.rs:650`) uses `width × depth`, which is unchanged.

### 2.6 Flora (WRAP-FLORA)

- **M** Seeds and dispersal:
  - `flora/seeds.rs:1289,1520,1648,1693,1761,3055`, all of the form `z < 0 || z >= depth`.
  - `:1561` "bounces off the glass rather than piling up against it". On a torus it crosses.
  - Conservation: a seed that used to bounce now lands across the seam. The mass ledger must still
    close.
- **M** Root boxes:
  - `flora/step.rs:1582,1791,2302,2484-2498,2551,2853-2892,4199,4943,5070,6162`.
  - The root geometry sync clips z at `0..depth` (see the test at `flora/step.rs:5024-5086`).
- **M** Groundcover and spread: `flora/groundcover.rs:276,1194`, `flora/groundcover_spread.rs:272`,
  `flora/cover.rs:202-223,678,1407,2958`, `flora/film.rs:105,148,350`, `flora/bloom.rs:339`.
- **M** Sky cones and light: flora reads `sky_visibility` and the `SkyCone`. It follows CORE and needs
  no own change beyond `flora/lib.rs:5401,6461,6473,7512`.
- **M** Plant edits: `flora/edit.rs:82`.

### 2.7 Colony steering, jobs and the brush (WRAP-APP)

- **M** `colony/route.rs:117-146` (`wrapped`, `steer`, `within`), `:210-316` (`prepare`, `resolve`,
  `haul_store`, `approach`). 76 `ring_m` lines across `assign.rs`, `commit.rs:118-152,525-596`,
  `jobs/dig.rs:91-160,252`, `jobs/butcher.rs`, `jobs/hunt.rs`, `jobs/build.rs`, `offer.rs`.
  This is a type change to `WrapM`.
- **M** Patch boxes: `colony/query.rs:141-154` (x arcs) become `Region`. `colony/boundary.rs`,
  `colony/designate.rs`.
- **D (contract)** The drag payload, frozen in CONTRACT (`design/colony-p1-plan-2026-10-21.md`
  §2.7.4, lines 413-415): `"box": {"x": [x0, len], "y": [y0, y1], "z": [z0, z1]}`.
  - On a torus z must be an interval like x: `"z": [z0, len]`.
  - Recommendation: switch z to `[start, len]` for every world (on a ring it never crosses), so there
    is one format, and regenerate CONTRACT's fixture files from the real types.
  - It touches `game/` (UI-SHELL's gdscript test reads the same fixtures). Do it in WRAP-APP's own
    worktree, never in the main checkout.
- **M** Blueprints: `colony/blueprints.rs:7`, "a doorway in the front wall (the low-z side)". On a
  torus low z is still a direction, so nothing breaks. Which way a door faces is his look call later,
  not part of this plan.

### 2.8 Picking, the camera and the session (WRAP-APP)

- **M** The free camera's focus stays on the first lap in x (`core/render_core/camera.rs:168-173`
  `wrap(width)`, `gpu/free_cam.rs:154-190,260`). It takes a z twin.
- **M** Picks and screen positions use "the nearest lap of the ring"
  (`gpu/hosted.rs:2078-2100`: `dx - w·round(dx/w)`). They need the z twin.
- **M** `gpu/hosted.rs:398-405` `ground(x, z)` returns None off the strip; on a torus it wraps z.
- **M** Session: `session/session.rs:2253`, `session/console.rs:655,674`,
  `session/view_state/vine.rs:140,366`, `session/watch.rs` (boxes across the seam,
  `session/watch_tests.rs:365-385` has the x twin), `session/vitals.rs`.
- **M** Observatory: `crates/cubarium-observatory/src/vitals.rs:296-303` `distance(a, b, RING_M)` and
  the stuck test (`:1537-1551`). Its z twin.
- **M** Sim edits and colony start: `sim/edit.rs`, `sim/colony_start.rs`, `sim/mode_scenes.rs`.
- **M (conditional)** `crates/cubarium-godot/src/mesher.rs:11-13,231,348`: the D-0004 Godot-side
  mesher has a `wrap_x` switch. Under D-0005 the Rust renderer draws the world, so it is ported only
  if it is still built and used. Otherwise it is left alone.

## 3. The renderer (WRAP-RENDER)

### 3.1 The free camera: laps in z

- **The dimensions.** `cubarium-gpu` gets the flag with its world dimensions (`wrap_z: bool` beside
  `(w, h, d)`), and as a WGSL override constant `WRAP_Z`. The ring's shaders then compile to what they
  are today, and a ring picture is pixel-identical by construction.
  - `wrapZ(z)` sits beside `wrapX` (`shaders/world.wgsl:229-237`).
  - Every texel fetch `textureLoad(voxels, vec3(wrapX(x), y, z))` becomes
    `vec3(wrapX(x), y, wrapZ(z))`.
- **The primary ray march** (`shaders/rcore.wgsl:795-821`). Today the world is "a slab in y … and z
  and a ring in x".
  - On a torus the z slab clip (`:807-820`) and the clamp at `:821` are compiled out. The march runs
    in z as it does in x, to `t1 = reach`.
  - `rcSkip` (`:173-190`) stops a brick at the x seam (`min(B, W - bx)`) and needs the same for z
    whenever `depth % B != 0`. The same goes for `rcB1`/`rcB2` (`:193-194`).
  - The loop exits on `c.z < 0 || c.z >= D` in `rcore.wgsl:215,281,414,423,439`, `rcore_water.wgsl:78,
    128,154,199,226,384,599`, `rcore_water_pass.wgsl:71,114,141`, `rcore_sky.wgsl:216,317,365`,
    `mesh_rtx.wgsl:77,144`, `mesh_raster.wgsl:112`, `world.wgsl:642,760-769,901` and
    `rcore_skycut.wgsl:33`. Each is gated on `!WRAP_Z`.
- **Laps for the raster passes.** `core/mesh_core.rs:677-694` `laps(view, dims, margin) -> Range<i32>`
  intersects the frustum with the slab's four planes (y and z) and returns the x laps. On a torus it
  drops the two z planes and returns a 2D lap set: `(Range<i32>, Range<i32>)`, x laps × z laps.
  - Its callers loop over both: plants and figures (`core/render_core/life.rs:14,84,1016,1140`),
    particles (`particles.rs:471`), drape cords and water.
- **Culling and LOD** (RC-LOD's row, `LifeCam::lod`): the per-lap cull already runs per instance. The
  cost risk is the count of laps: see the next point.
- **How far out to draw.** Use the camera's reach, as the ring does today: `zoom + REACH_PAST_FOCUS`
  (1200 voxels; `core/render_core/camera.rs:20-21,208`).
  - At 512 that is about 2–3 laps each way at normal zoom. At `ZOOM_MAX` (4096) it is about 10.
  - The ray-marched terrain and water cost per pixel, not per lap, so their laps are free.
  - The raster passes multiply by laps: a 21 × 21 = 441-tile worst case at maximum zoom.
  - Proposal (a performance call, not a look call): draw plants, figures and particles only on laps
    whose nearest point is within the distance at which a body is still ≥ 1 px. Past that the terrain
    still repeats.
  - Whether the land should repeat at all when zoomed out is §6 Q4.
- **The slicer** (the max visible level, `set_slice`) is a y cut. It doesn't change.
- **Water** (`shaders/rcore_water*.wgsl`, `core/mesh_core/water.rs:855-859`, the widened column span
  "x on the ring, wrapped") takes the z twin. The water fill/fade on the seam rows is tested by
  translation.
- **Sky** (GPU): the sky bake (`shaders/sky_bake.wgsl:53`, `core/sky_bake.rs:423`), the sky cut and its
  frame bound (`core/render_core/skycut.rs:269-287,1196`, `skycut_bound.rs`) and sun visibility
  (`gpu/sunvis.rs`). Rays wrap in z and leave only through the top, as on the CPU (§2.4), and the
  bound's "brick faces crossed in x … and the seam once a lap" counts z too.
- **Uploads and bricks.** The upload walks rows `while z < depth` (`core/upload.rs:402`), and dirty
  bricks at the seam use the same partial-brick rule as x: the dig-across-the-seam test
  (`gpu/tests/dig_path.rs:149`) gets a z twin.
- **The CPU packer** (`app-voxel/stand.rs:578,620,838,1430-1646`, `animal.rs:1385-2022`,
  `figure.rs:1481,1545`, `model.rs:996-1110`, `fruit.rs:212`): cell and part grids clip z at the ends.
  They wrap on a torus. `ring_delta` (`figure.rs:1545`) becomes `WrapM::delta`.
- **Light** (`gpu/light.rs:988,1981`) and `gpu/voxel.rs:2668`: these are neighbour reads, ported.
- **Weather.** The cloud and rain pattern is "nudged to a whole number of laps round the ring in
  3600 s" (`crates/cubarium-gpu/src/weather.rs:428`, `gpu/weather.rs:295-306,397`). On a torus it must
  be periodic in z too, or the clouds cut at the z seam. Periodic noise in z (§4) or a pattern that
  doesn't vary in z would do. Which of those is a look detail for the renderer worker to show, not to
  pick.

### 3.2 The fixed (ambient) view on a torus

- Today the fixed view is a sheared orthographic section through `z = 0`. It walks the depth slabs
  front to back (`shaders/voxel.wgsl:1-14`, `app-voxel/project.rs:4-11`).
  - The landform rule (memory "voxel landform rule") keeps it readable: low ground at the glass, peaks
    at the far edge, terrain never occluding terrain.
  - Its shading leans on "the back continues" and "the front edge" (`shaders/voxel.wgsl:115,139,463,
    543-579,663,749,1114,1134,1269,1851`).
- A torus has no glass and no back, so the fixed view needs a new answer. That is **§6 Q1**.
- Whatever he picks, the walk's mechanics are the same: an explicit cut `z0`, slabs in order
  `z0, z0 + 1, …` wrapped, and `D` slabs or a window of fewer.
- Until he answers, WRAP-RENDER builds the free camera's laps, and the fixed view on a torus shows
  option A below, behind the flag.

## 4. Terrain (WRAP-TERRAIN)

### 4.1 Periodic noise in both axes

- `voxel/noise.rs:1-18` is periodic in x by construction: the lattice period is the circumference,
  and x is reduced modulo it before it touches the lattice. It says plainly: "Depth is not periodic:
  `z = 0` is the viewing plane and `z = depth-1` the back wall".
- On a torus, add a z circumference `C_z = depth·voxel_m`.
  - A `torus_noise(x_m, z_m, c_x, cells_x, c_z, cells_z, seed)` (and a 3D twin of
    `ring_noise_3d`, `:137`) reduces both coordinates and wraps the lattice index in both axes.
    `cells_z = ring_cells(C_z, λ)` gives a whole number of cells in z (`:39`).
  - The test is exact: `f(x, z) == f(x + C_x, z) == f(x, z + C_z)` bit for bit, as the ring's is.
  - fbm, ridged noise and the domain warp (`:207,234`) go through it, so a warp can't smuggle in a
    seam.
- The ring keeps calling `ring_noise` unchanged, so ring worlds stay byte-identical.

### 4.2 Today's generator on a torus

- **The terrarium is a profile in depth** (`voxel/terrarium.rs:1-51`): a foot at the glass rising to a
  crest at the back wall, cut into terraces that drift round the ring.
  - Shelves, halls and arches are all oriented to the glass ("seen through the glass in section",
    `:20-26`).
  - The lake sits at the massif's foot near `z = 0`. The ground "climbs gently to the back"
    (`:1176-1187`).
- Laid on a square torus as it is, the crest at `z = D - 1` meets the lake at `z = 0`: a wall of the
  crest's full height, standing on the seam. Seamless in the sense that nothing is mismatched, but
  it is a cliff nobody designed.
- Three ways to make the profile periodic in z:
  1. **A scarp.** Keep the tilt and build the drop deliberately: the crest ends in a cliff whose foot
     is the next lap's lowland. Erosion and talus then run across it like any other cliff (`erosion.rs`
     wraps once its neighbours do).
  2. **A ridge.** Mirror the profile: rise from the lake to a crest at `D/2` and fall to the lake again
     across the seam.
  3. **No plateau on a torus.** The tilted type is ring-only, and square worlds use the massif and
     the crater.
- That is the plateau's look, so it is **§6 Q2**.
- **Mechanical in every option:**
  - the heightfield's `x.rem_euclid(w)` folds gain z twins (`voxel/terrarium.rs:942,1122-1162,1184-1187,
    1225,1376-1448,1673-1681,1893,1948-1958`; 81 x lines, 17 z lines);
  - `voxel/generate.rs:245,351,434,461,741,831,937,1193,1281` (13 / 23);
  - `voxel/landform_rows.rs` (17 z lines: rows phrased as shares of depth);
  - `voxel/tidy.rs`, `voxel/erosion.rs:190-201`.
- **Hollows and the camera rule.** `voxel/hollows.rs:16-18` keeps only hollows the 30° section
  through `z = 0` can see (`floor_is_visible`, the same arithmetic as `generate::visibility_pass`).
  - On a torus with the free camera that rule has no camera.
  - Proposal: on a torus keep hollows connected to the sky, and drop the visibility pass. Whether to
    keep a visibility pass for the fixed view follows from §6 Q1.
- **The walk gate.** `voxel/walk.rs:1-11` asks "Can a body get all the way around the ring on foot?"
  (x wraps; front and back are walls).
  - On a torus the gate becomes: the walkable support faces form one component, counted across both
    seams.
  - Plus, so that both seams are real routes: a body can cross the x seam *and* the z seam.

### 4.3 SC2's map types on a torus (after SC2-GEN; `sc2-study`, `fb652cf0`)

- **Massif and crater.**
  - They lay the ring round the map's centre column: the bearing is around the ring, and the radius
    runs from glass to back. Summit and basin are inside, and the low rim is at the map's edge.
  - On a torus, take the radius with the torus distance from the centre (`Wrap::dx`/`dz`), so the
    centre can sit anywhere.
  - Then blend the outer band into a periodic lowland: `h = lerp(h_radial, h_lowland, s(d_seam))`,
    where `d_seam` is the distance to the nearest seam line, `h_lowland` is torus noise, and `s` goes
    from 0 at the rim to 1 at the seam.
  - At the seam `s = 1` on both sides, and `h_lowland` is periodic, so heights match across both seams
    and at the corners, where the radius is √2 times the edge distance.
  - The crater's `outer_fall` runs to that rim band.
- **Plateau**: §6 Q2.
- The order matters. TERRAIN's SC2 part waits for SC2-GEN to land on main: both edit
  `voxel/terrarium.rs`, which already has 81 wrap lines.

### 4.4 Springs, rivers and lakes on a torus

- **Springs.** Their placement fractions of depth (`spring_offset_fraction`, `spring_depth_fraction`)
  become places chosen on the heightfield, high plateaus as today. For several small springs feeding
  a river (roadmap §8, water on big maps), that goes with SC2-GEN's water plan.
- **Rivers.**
  - The creek follows the course that scores best: its fall, waterfalls and run round the ring
    (`voxel/terrarium.rs:30-39`, `overflow_route` `:1916`).
  - The course search and the channel cut take wrapped steps in both axes. "How far round the ring"
    becomes path length.
  - A score term for "how much the camera sees" (the fixed view) has no meaning on a free-camera torus
    and drops there.
- **Lakes.**
  - The priority flood outward from the lake (`voxel/generate.rs:831`, "x wrapping and the front
    …") wraps in z.
  - A lake may straddle a seam, and the grading and rest are tested there (§5 checks).
  - The lake's "rows behind any lowland and short of every column's back end"
    (`voxel/terrarium.rs:1543-1634`) is strip geometry. On a torus the lake is a basin in the plan
    (the crater's basin, the massif's foot).
- **Drainage.** "`None` only at the ring's single lowest column" (`voxel/erosion.rs:204-205`). On a
  torus it is the same with z neighbours: one sink per closed basin, and the flood routes the rest.

## 5. Packages, in order

```
WRAP-CORE ──┬── WRAP-FAUNA (route half + port half)
            ├── WRAP-FLORA
            ├── WRAP-RENDER ── (fixed view after §6 Q1)
            ├── WRAP-APP
            └── WRAP-TERRAIN ── (SC2 part after SC2-GEN; plateau after §6 Q2)
```

- After CORE, the five layers touch disjoint crates, so they run in parallel.
- Each package's twin tests come from a separate **test-author** pass (Opus, high). CORE's are
  written first, from §1's API and laws. The layers' are written from §2's bullets, independently of
  the diffs.
- A torus world a person can fly needs CORE, RENDER, APP and TERRAIN's first part (§4.1–4.2). It also
  needs the `w512` preset merged from `live-512` (`ebe08fea`) or recreated, with `topology = "torus"`.

| Package | Lane | Interface to the others | Files (main) | Size |
| --- | --- | --- | --- | --- |
| **WRAP-CORE** | Opus, effort xhigh | Provides `rules/wrap.rs` (`Wrap`, `WrapM`, `Span`, `Region`), `Topology` on `Config` with its registry row, `Config::wrap()/wrap_m()/index_at()`, the cache keys, the banned-idiom guard, and a tiny torus fixture builder (a flat and a bowl world, any size) for every layer's tests | `rules/wrap.rs` (new), `rules/water/{mod,pipes,sleep}.rs`, `voxel/{config,world,water,edit_log,hydrate,world_rows,registry}.rs`, `design/parameters.md` | ≈ 1–1.5 worker-days |
| **WRAP-FAUNA** | Two halves. **Route half** (Opus high): `route_l0/ver/splice/wet`, `live_grid`, `near`, `flight`, `sim/habitat.rs`, the den and territory read. **Port half** (Codex gpt-6.1-sol, high): the `ring_m → WrapM` sweep and the `z < 0 \|\| z >= depth` idioms in the rest | Consumes CORE's API only | `fauna/**` (≈ 63 prod files), `sim/{habitat,arena,engagement}.rs` | ≈ 1.5 worker-days (0.75 + 0.75) |
| **WRAP-FLORA** | Codex gpt-6.1-sol, high | Consumes CORE (`Wrap`, `SkyCone` as `Region`) | `flora/{seeds,step,cover,film,groundcover,groundcover_spread,bloom,lib,edit}.rs` | ≈ 0.5 worker-day |
| **WRAP-RENDER** | renderer-worker (Opus, high) | Consumes `Topology` through the session's view feed. Provides `wrap_z` in `cubarium-gpu`'s world dims, the WGSL `WRAP_Z` override, 2D `laps`, and an explicit fixed-view cut `z0` | `crates/cubarium-gpu/src/**`, `shaders/*.wgsl` (19 files), `gpu/{voxel,light,sunvis,plants,weather}.rs`, `app-voxel/{stand,animal,figure,model,present,project,fruit}.rs` | ≈ 2 worker-days, plus the fixed view after §6 Q1 |
| **WRAP-APP** | Opus medium for the picks, camera and payload contract (crosses Rust, GDScript and fixtures); the colony's `ring_m` sweep can go to Codex gpt-6.1-sol, high | Consumes CORE and RENDER's `wrap_z` in camera and picks. Changes CONTRACT's payload z to `[start, len]` and regenerates the fixtures | `colony/**`, `session/{session,console,watch,vitals,view_state/vine}.rs`, `crates/cubarium-observatory/src/vitals.rs`, `gpu/{hosted,free_cam}.rs`, `core/render_core/camera.rs` (focus wrap), `sim/{edit,colony_start,mode_scenes}.rs`, `game/` in its own worktree (drag payload, fixtures) | ≈ 1 worker-day |
| **WRAP-TERRAIN** | Opus high | Consumes CORE. Provides `torus_noise`, today's generator on a torus (per §6 Q2), the walk gate on two seams, the hollows rule, springs/rivers/lakes on a torus; then SC2's massif and crater on a torus | `voxel/{noise,terrarium,generate,landform_rows,hollows,erosion,tidy,walk,recipe}.rs` | ≈ 1.5 worker-days, plus ≈ 0.5 for SC2 after SC2-GEN |

The total is about 8 worker-days. With the layers in parallel after CORE, that is about 3 calendar
days. UNWRAP estimated 3 worker-days for the opposite change; the torus adds the 2D laps, periodic
terrain and the payload contract.

### 5.1 Checks

**Every package.** Workers never wait on runs (`~/.claude/CLAUDE.md`). Anything over 5 minutes goes
through labd (`lab submit`), with one waiter in the parent.

- `cargo check --workspace --all-targets` and the `rtx` check.
- Its twin tests run once, in a debug build (the aliasing hazard, §1.3).

**The ring stays as it is.** This is the gate for every package.

- **Byte-identical strips.** Generate each shipped strip preset at base and at tip in one job, and
  compare the world bytes. Don't pin a hash (memory "no pinned world hashes").
- **The same ring census.** A short check of 8 seeds × 60 min (memory "short checks, not 6 h") at
  base and tip in one job.
  - If stepping is deterministic, compare snapshots byte for byte. If not, the tip's census must sit
    within base-vs-base spread.
- **Ring pictures pixel-identical** ABA for WRAP-RENDER. `WRAP_Z` off compiles today's shaders.

**Torus checks**, by package:

- **CORE**
  - The `Wrap`/`WrapM`/`Span` laws (§1.2) as property tests.
  - **Conservation across seams.** Water on a torus bowl with a flow driven across the z seam and the
    corner: the ledger (`expected_stored`) closes every tick.
  - **Translation invariance.** A torus world rolled by `(dx, dz)` across both seams steps to the
    rolled result: water within float tolerance (sum order may differ), sky visibility exactly.
  - A lake straddling the z seam reaches rest with one level, then sleeps and wakes on rain.
  - Save round trip of a torus config. A save without the field loads as a ring.
- **FAUNA**
  - An animal walks across the z seam and across the corner: the pose stays continuous, there is no
    teleport, and the route goes through the seam, not round the long way.
  - A hunt and an escape across the z seam. Senses and scent are translation-invariant.
  - The route splice is the same after an edit at a seam chunk as after a full rebuild.
- **FLORA**: seeds cross the z seam and the mass ledger closes. A root box straddles the seam. A
  rolled world grows the same stands.
- **RENDER**
  - A torus world and its rolled copy render the same picture (ABA).
  - 2D `laps` against hand-worked frusta.
  - A dig straddling both seams, patched, draws a full pack (the twin of `dig_path.rs:149`).
  - Water and figures drawn across the z seam.
- **APP**
  - Picks across the x seam, the z seam and the corner name the same cell (the twin of
    `hosted_pick_tests.rs:576`).
  - The free camera's follow takes the short way across z (the twin of `free_cam.rs:779`).
  - A brush box across the z seam is one box with the same cells as its rolled copy.
  - The payload fixtures are read by both the Rust and the gdscript tests.
  - Colony steering and a seam-straddling dig order complete.
- **TERRAIN**
  - The noise is exactly periodic in both axes (bitwise).
  - Seam steps are no larger than interior neighbour steps: the 99th percentile of height difference
    across each seam is at most that inside, for 8 seeds.
  - The walk gate passes on both seams. Springs reach the lake.
  - Strip presets stay byte-identical, as above.

## 6. Risks, and the questions for Wrysk

### 6.1 Risks

- **Aliasing instead of a crash** (§1.3): a missed z check reads the next row up in release builds.
  The guard test and a debug-build seam soak in each package catch it.
- **Spans that lap themselves.** Any neighbourhood with `2r + 1 ≥ depth` counts columns twice on a
  torus. The x side already guards against this (`fauna/body.rs:4956`, `span.min((width - 1)/2)`).
  `Wrap::z_span` does the same, and CORE's depth floor bounds it.
- **Partial seam chunks and bricks** whenever `depth` isn't a multiple of a chunk (route L0 `CHUNK`,
  wall cells, render bricks of 4 and 16). The x seam already has them; the z seam copies its rule.
- **Translation tests need tolerances.** Parallel water sums in a different order once the world is
  rolled. Keep exact equality for geometry, the sky and noise. Use float tolerances for water and
  statistics for fauna.
- **Raster cost of 2D laps** at far zoom (a 441-tile worst case). The ≥ 1 px rule (§3.1) is a
  performance call. If he wants the land to repeat at far zoom (§6 Q4), terrain repetition stays.
- **The landform rule has no back.** Any torus terrain will occlude itself from the fixed angle. That
  is a fixed-view question (§6 Q1), not a generator fix.
- **Branch collisions.** SC2 (`sc2-study`) and LIVE-512 (`live-512`) are both off main. TERRAIN's SC2
  part edits `terrarium.rs` after SC2-GEN. The flyable torus needs `w512` merged.
- **Saved 512² worlds stay rings.** Correct by the save rules, but he should hear it in one line when
  the flag lands.
- **The CONTRACT payload change** touches `game/` and the fixtures UI-SHELL reads. It goes in one
  commit with both tests.
- **Weather and sky patterns** that are periodic only in x would cut at the z seam. RENDER and CORE
  test them by translation.

### 6.2 Questions for Wrysk

They are look and gameplay only. Bring them to him one at a time (skill one-at-a-time), not as a list.
The order is the order they block in.

- **Q1 (answered: free camera only on a torus; see "His call"). What does the fixed (ambient) view show on a torus world, which has no back wall?**
  - **A. A cut diorama.** Today's view as it is, cut through the world at a line you can move. The
    near cut looks like today's glass. Behind it the land runs one full world deep to the same line
    seen from behind, with open sky above the far edge, not a back wall. Hills in the middle may hide
    what's behind them.
  - **B. A window.** Today's view on a band only as deep as today's strips (6–12 m), cut front and
    back, at a place you can pan in both directions. It keeps today's proportions; the rest of the
    world is off-picture.
  - **C. No section at all.** The fixed view becomes the free camera held at the fixed view's angle,
    with the land continuing to the horizon in every direction.
  - **Suggestion: A.** It keeps today's look and renderer, and it is the cheapest. B and C can follow
    if A reads badly.
- **Q2 (answered: A now, B and the massif/crater soon; see "His call"). The tilted plateau on a torus: where does the high edge go?**
  - **A. A scarp.** The plateau tilts up to its crest and ends in a cliff that drops to the next
    lap's lowland.
  - **B. A ridge.** It rises to a crest in the middle and falls back down on the other side.
  - **C. Ring-only.** The plateau stays a strip-only map type, and square worlds use the massif and
    the crater.
  - **Suggestion: A.** It keeps the plateau's one-sided tilt, and a tilted block with a steep scarp
    is a real landform. Erosion and talus treat the cliff like any other.
- **Q3. Which worlds wrap both ways?**
  - **A.** Only the square presets (512² and any later square ones).
  - **B.** Square presets, plus a custom size wraps both ways whenever it is square.
  - **C.** A "wrap both ways" toggle in the picker for any size, defaulting on for square sizes.
  - **Suggestion: B.** It matches "512sq worlds wrapped at both sides", leaves the strips untouched,
    and adds no new control.
- **Q4. Zoomed out, does the land repeat in both directions?** The ring already repeats in x when
  zoomed out ("thats fine").
  - **A.** The same on a torus: the world repeats in both directions as far as the camera reaches.
  - **B.** One copy only: past one world's width in any direction, sky.
  - **C.** Repeats, but laps past the first fade into haze.
  - **Suggestion: A.** It is what he already accepted for the ring, and it costs nothing for the
    terrain. Plants and animals on far laps are dropped below a pixel either way (§3.1).
