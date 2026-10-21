---
design_status: exploration
last_reviewed: 2026-10-20
decision_refs: []
---

# Animals into the ECS: the plan (2026-10-19)

**Wrysk's call** (design/colony-sim-roadmap-2026-10-19.md §8, last entry): the animals move into the
ECS over the next couple of days, and the plants stay in their store. His words: "once again why i kept
suggesting ecs, cuz it woulda forced us to better organize write access" and "we should try to get
animals moved over the next couple days though". FAUNA-PAR (branch `fauna-par`) lands first. Its rules
read a frozen view and their own body, and push shared writes as claims applied serially in body order.
This plan builds on that shape.

What this plan keeps from policy:
- Results don't depend on the thread count. One thread and N threads give the same animal layer,
  byte for byte, on the static and frozen-water schedules.
- No rule changes its meaning. The only change allowed is ordering within a tick, and each slice lists
  the places where that ordering changes.
- New schemas refuse old worlds.
- Every ecological number stays a serde field with a registry row. This plan adds no ecological
  numbers.
- No `unsafe`. Bevy's derives (`Component`, `Resource`, `SystemParam`, `QueryData`) compile under the
  fauna crate's `#![forbid(unsafe_code)]`. The micro-bench below checked this.

Every choice below is an engineering call. The plan has no open questions for Wrysk (§6).

## 0. What the code is today (the numbers the plan rests on)

- **The animal store.**
  - `Fauna` (`crates/cubarium-voxel-fauna/src/lib.rs:4442`) holds `animals: Vec<Animal>`, sorted by id.
  - It also holds about 40 id-keyed side maps: `steer`, `pressed`, `rove`, `percepts`, `hounds`,
    `place_memory`, and others.
  - Its shared state includes the config, the ledger, tallies, packs, route caches, scent, beacons,
    clutches, the larva field, the nest window and the tap.
  - `size_of::<Animal>()` = **2,184 bytes** (measured). `Animal` is `Copy`. Its biggest parts are
    `HuntMemory` 424, `GutSeedLots` 336, `ReproductionState` 256, `Stomach` 192, `ColonyStores` 168
    and `IntentRecord` 160.
  - `size_of::<Fauna>()` = 33 KB.
- **The read contract.**
  - `FaunaView { animals: &[Animal], .. }` (lib.rs:4136; `Fauna::view` lib.rs:6817) is what every
    reader uses.
  - Outside the fauna crate there are about 1,380 `view()` calls, and `Fauna` is named 544 times.
  - Inside the crate, `fauna.animals` appears about 1,620 times.
  - Direct writes:
    - non-test code: about 90 `animals[..].field =` and 106 `&mut` / `iter_mut` / `push` / `retain`
      sites;
    - tests: 103 and 69 of those;
    - other crates: none.
- **The size of the crate.** 72k lines of non-test code and 72k lines of tests.
  - Internal functions: 293 take `&mut Fauna` and 246 take `&Fauna`, most with a body index `i`.
  - Tests call `Fauna::step*` directly 404 times; other crates call it about 40 times. A bare `Fauna`
    stepped against a borrowed `&World` and `&mut Flora` must keep working.
- **The tick.**
  - Three parts in `step.rs`:
    - `begin` (:189) holds terrain and maintenance;
    - `read` (:282) holds the litter and scent field, then the controller stage (:1704: windows,
      observe, reflex/override rules);
    - `finish` (:327) holds the act, kicks and hits, groom, births (:5588), deaths and burrs.
  - In `crates/cubarium-voxel-sim/src/lib.rs`, the overlapped tick (:514–559) runs
    `sys_bio_begin`, `sys_bio_reads` and `sys_bio_finish` (:1172–1239) on the multi-threaded executor
    **beside the water leg**. `sys_bio_reads` runs the plants' reads beside the animals' through
    `side_by_side` (:1243).
- **Randomness is already order-free.** Every draw is keyed `(domain, seed, animal id, tick)`
  (step.rs:55). Nothing keys on a slot index.
- **Saves.** Postcard of the whole `Fauna` struct, plus the named config document and brain memories
  (`snapshot.rs:230` `SCHEMA = 94`, `encode` :254).
- **Controllers.** `FounderControllers` (controller.rs:418) is a `Vec<(id, Box<dyn Controller>)>`.
  `Controller: Send + Sync` (:134).
- **FAUNA-PAR's working tree** (uncommitted; `.claude/worktrees/fauna-par/.../own.rs`):
  - `Own` holds `me: Animal`, a copy of the deciding body.
  - `Side` holds copy-on-write slots for 22 side maps: pressed, steer, walk_targets, walk_pending,
    walk_shun, wading, trapped, drop_plans, rove, forage, ls_teach, call_answer, rest_asks, percepts,
    excursions, mother_seen, route_flee, tree_checks, check_walks and nest_trips.
  - Claims are `Box<dyn FnOnce(&mut Fauna) + Send>`, applied in body order.
  - A bail sends the body to a serial lane.
  - `Deref<Target = Fauna>` gives the frozen read.

  This plan maps onto exactly that shape (§2).

## 1. Entity and component layout

**One bevy World holds the animals, and it starts out inside `Fauna`.**
- `Fauna` becomes the owner of a `bevy_ecs::World`, so a bare `Fauna` is still a complete animal layer
  for tests and tools.
- `Sim::new` builds the tick around it. The Sim's ECS world *is* that world, and the voxel and plant
  layers are inserted into it as resources: `Sim` holds the `Fauna` and uses `fauna.ecs` where it used
  `ecs`.
- So `Sim::fauna() -> &Fauna` keeps its signature, and the 544 outside mentions don't change.
- The colony layer's components and systems join the same world, so a colonist is an animal entity
  plus colony components.
- `FaunaLayer` (used only in the sim crate's `lib.rs`) goes away.

**Entities.** One per body: `AnimalId(u64)` and `Body(Animal)`.
- `Body` is today's `Animal`, whole. It is one component for this move.
- Splitting `Animal` into motion, physiology, gut and so on would change every function that takes
  `&Animal` (the strike capsule, prey checks, senses), about a thousand signatures, for no measured
  gain. Every stage writes the body, so splitting buys scheduler concurrency only.
- Splits happen later, only where two systems would run side by side and conflict only on `Body`.
  - First candidates: `ColonyStores` (168 B, sessile tree-guard colonies only) and `Anchor`. These
    become sparse components, so `With<Anchor>` replaces the `set_anchored_aside` / `restore_anchored`
    dance.

**Side maps become components** (in Phase C, §5). Each id-keyed per-body map becomes one component on
the body's entity:
- the 22 in FAUNA-PAR's `Side` list;
- and the rest: `place_memory`, `place_cache`, `hounds`, `brain_memory`, `brain_bouts`, `hound_teach`,
  `kickers_seen`, `flushes`, `heard`, `pack_hint`, `forced_own`, `lying_up`, `host_quests`,
  `pack_paths`, `den_paths`, `pup_den_paths`, `hunt_paths` and `groom_contacts`.

A despawn then removes all of a body's side state at once. Today each death has to prune every map,
and a map that is never pruned is exactly the "grows over a run" suspect FAUNA-PAR is chasing.

Measured: a component write is 2× faster than an `FxHashMap` entry (1.4 µs against 2.9 µs per 1,000
bodies).

**These stay resources** (dense, shared and not per body):
- **`FaunaCore`**: today's `Fauna` struct, renamed. It holds the config, tick, ledger, tallies, packs,
  route caches and versions, `pack_routes`, scent, beacons, clutches, larvae, the nest window, the tap,
  seed voids, pack events, `open_air`, `face_sky`, ledges, carcass sites, factories and the policy
  arrays.
  - Phase C splits it into `FaunaConfig` (read-only inside the tick), `Ledger` with the tallies
    (written only by apply systems), and the caches.
  - Once split, a per-body stage cannot write the ledger: it can only claim.
- **The roster**: `animals: Vec<Animal>`, id-ordered. It is now the frozen copy of the bodies, not
  their store.
  - It is the frozen view that rules read other bodies from, which is FAUNA-PAR's semantics.
  - It is also the published view behind `FaunaView.animals`, which the renderer, Godot feed,
    observatory, tap and tests read.
  - It is rebuilt from the components at defined sync points (§2), and is always equal to them at the
    end of a tick.
  - It lives in `FaunaCore` until Phase C, then moves to its own read-only `Roster` resource.
- The live grid (`senses::LiveGrid`), the senses' shared fields, the route graphs (`route_l0` and
  others) and per-founder controller factories.

**Ids and `Entity`.** Ids stay the identity everywhere: saves, taps, the observatory, the renderer and
Godot feeds, claims, RNG keys, and the public API.
- `Entity` never leaves the crate. It is never saved, never sorted on, never hashed into a draw.
- **`IdIndex`** is a resource: a `Vec<(u64, Entity)>` sorted by id. Births append, because `next_id`
  only rises; deaths remove.
- It gives the deterministic order (bevy's table order is insertion order with swap-remove), id-ordered
  roster gathers, and lookup by id for serial systems (`Query::get`).

**Determinism rules:**
1. A parallel system writes only the components of the body it is iterating, and reads only frozen
   data: the roster, `Res<..>` and its own body.
2. Anything a parallel pass produces for others (claims, events, newborns) is gathered per thread
   (`bevy_utils::Parallel`), then **sorted by `(body id, sequence)`** before a serial apply.
   - Never `ParallelCommands`: its apply order depends on the thread count.
3. Serial systems walk `IdIndex`.
4. Float folds happen in id order inside the apply.
5. `par_iter_mut` panics without an initialised `ComputeTaskPool` and runs on the process pool's size,
   not on the `threads` argument (bench, below). Each stage branches the way `par.rs` already does:
   `threads > 1` → `par_iter_mut`, else `iter_mut`.

## 2. Systems, in today's tick order

Each stage is a function over a narrow `#[derive(SystemParam)]` bundle. That bundle is the declared
read/write set, and it is where the ECS enforces write discipline. Two drivers run the same functions:
- **The Sim.** `sys_bio_begin`, `sys_bio_reads` and `sys_bio_finish` stay three regular
  (non-exclusive) systems. Each takes `Res<LaggedWorld>` / `ResMut<FloraLayer>` plus the union of its
  stages' bundles, and calls the stages in order.
  - This keeps the water ‖ bio overlap and `side_by_side` exactly as they are.
- **Standalone** (`Fauna::step*`, for tests and tools). The owner holds one `SystemState` per bundle
  and runs the same stage functions in the same order on its own world, against the borrowed `&World`
  and `&mut Flora`.
- The order list exists once, in `step/mod.rs`.

**Why the Sim doesn't get one bevy system per stage now:**
- Every stage writes `Body`, so the scheduler would chain them anyway.
- Inside the bio leg, any `ApplyDeferred` sync point is an exclusive system. It would wait for the
  water leg and break the overlap.
- So **structural changes (spawn and despawn) are deferred to the `Settle` barrier**: births and
  deaths are roster rows plus a pending list until then. In standalone mode they apply at the end of
  the tick.
- Scheduler cost isn't the reason: 40 trivial systems cost 20–24 µs per run on the multi-threaded
  executor, against 0.5 µs on the single-threaded one.

**Sync modes.** During the move, a stage is in one of two modes:
- **roster mode**: legacy code on `&mut FaunaCore`, which writes roster rows;
- **component mode**: a ported system on `Query<(&AnimalId, &mut Body, ..)>`.

The driver keeps a `RosterSync` state: fresh, roster ahead, or components ahead.
- Before a stage in the other mode, it scatters the roster into the components, or gathers the
  components into the roster, in `IdIndex` order.
- Measured: 46 µs per 1,000 bodies, the same as a `Vec` clone (an unordered gather followed by a sort
  costs 3–4× that).
- In the worst interleaving during the move that is about 6 syncs, ~0.3 ms a tick at 955 bodies. At
  the end of the move it is 2–3 refreshes.
- `Fauna`'s `DerefMut` (tests, `Sim::fauna_mut` edits, god tools) marks the roster ahead, so the next
  stage picks up the change.

| # | stage (today) | reads | writes | where its parallelism comes from | owner |
| --- | --- | --- | --- | --- | --- |
| 1 | `begin`: tick, clock, sky, terrain | voxel view | `FaunaCore` clock fields; own `Body` (terrain) | per body | S2 |
| 2 | maintenance: renew_dens, circadian, rain_latch, maintenance, drain_riders, digest, n_pool, heal, egg_upkeep, grow, disperse, drop_off_grown, void_guts, gut seeds, pack upkeep, nurse | roster, config, flora view | own `Body`; **claims** for riders and hosts, nurse (mother → young), pack upkeep and dispersal membership, dung and gut-seed deposits to flora `ground`, ledger | `par_iter_mut` per body; apply in id order | S2 (heal is S1's template) |
| 3 | field: senses `update`, scent field (every `UPDATE_TICKS`) | roster, flora view | `SenseField`, scent resource | already one pass; can run beside 4 (disjoint resources) | S6 |
| 4 | windows: occupancy windows, remote perception, light, nectar | roster, live grid, voxel view | live grid / window scratch (resources) | bands, as today | S6 |
| 5 | observe and answer (controllers' read side) | roster, windows, percepts | `Brain` (controller memory), held answers | `par_iter_mut` over `(&Body, &mut Brain)`, replacing `par.rs` jobs | S3 |
| 6 | reflex / override rules (FAUNA-PAR's write side), intent records, held actions | frozen `&FaunaCore` + roster | own `Body` and own side entries; claims; bail → serial lane | `par_iter_mut`; claims and bails applied in id order | S3 |
| 7 | act: motion, feeding (`take_*`), strikes, then kicks, `vigil::pry`, hits, groom | roster (others as at the stage's start), flora | motion: own `Body` (parallel). Feeding: `ResMut<FloraLayer>`, serial in id order (two eaters on one stock keep today's first-come order). Hits and kicks: events applied serially (today's design) | motion `par_iter_mut`; the rest serial | S4 |
| 8 | births (FAUNA-PAR's split) | roster | newborn rows plus pending spawns (barrier); parent `Body`; ledger via apply | decisions in parallel (FAUNA-PAR), apply serial | S5 |
| 9 | desiccation and deaths, burrs | roster | dead → pending despawn (barrier), corpses to flora (serial, id order) | per-body checks in parallel; apply serial | S5 |
| 10 | barrier (`Settle`) | n/a | spawn and despawn, `IdIndex`, final roster refresh | n/a | S5 |

**How FAUNA-PAR's pieces map:**
- `Own.me` (a copy) becomes the `Mut<Body>` that `par_iter_mut` hands out, so the copy-in and
  write-back go away.
- `Own.base: Frozen(&Fauna)` becomes `&FaunaCore` (roster plus maps) inside the parallel closure. The
  owner's `ResMut` reborrows it as shared for the loop.
- `Side` slots stay copy-on-write over the maps until Phase C moves the maps into components. The
  `side!` macro is the only seam that changes; rule bodies don't.
- Claims stay `Box<dyn FnOnce(&mut FaunaCore) + Send>`, after the rename. They are gathered per thread,
  sorted by `(id, seq)`, and applied by a serial apply in **roster mode** (gather, apply, scatter).
  - So claims that write another body need no rewrite, and Commands are never used for them.
- `Bail` keeps its serial lane: bailed ids, in id order, on a live `Own` in roster mode.

## 3. Controllers, brains, tap, observatory, saves, feeds

- **Controllers and brains.** `FounderControllers` becomes a `Brain(Box<dyn Controller>)` component
  (S3).
  - `Send + Sync` already holds.
  - `set_controller(id, ..)`, `take_controller` and `has_controller` keep their signatures as owner
    methods.
  - Factories and `policy_driven` / `policy_digest` stay per founder in `FaunaCore`.
  - Parked brains change nothing: heuristics are the rules in stage 6, and a body without a controller
    has no `Brain`.
  - Brain memories for saves are read in `IdIndex` order.
- **Dry teachers.** `dry::before` clones the whole layer. It is off while brains are parked. The
  owner's `Clone` rebuilds a world from `FaunaCore` plus the component list (a macro over the same
  table the save uses).
- **Tap.** `ActionTap` stays in `FaunaCore`, as BTreeMaps by id. Its pushes are claims, so it is
  unchanged.
- **Observatory** (`cubarium-observatory` query.rs, vitals.rs) reads `Sim::fauna()` or a bare `Fauna`
  through the owner's `Deref`. Unchanged.
- **Renderer and Godot feeds** (`cubarium/src/voxel/animal.rs`, `cubarium-session` store and feed)
  read `fauna.view().animals`. That is the roster, which is equal to the components at the end of the
  tick. Unchanged.
- **Saves.**
  - S1 keeps schema 94's layout. The roster is serialised as `animals`, exactly as today, and decode
    rebuilds the entities from it, so there is no bump.
  - **S7a bumps to 95**: the side maps leave `FaunaCore`, and the save carries per-body records
    (`Animal` plus each saved side component), in id order. 94 is refused.
  - Run-scoped readouts stay skipped.

## 4. Cost risks, measured

The micro-bench is a throwaway crate in `.claude/worktrees/fauna-ecs-bench/ecsbench/`, never merged.
- It runs bevy_ecs 0.19.1 in release, with a `Body` of 2,184 B (today's `Animal`).
- The desktop's load average was about 24/32 throughout. Single-thread comparisons are robust;
  parallel figures carry noise.
- Figures are medians, in µs per pass, from the 1-thread run except the 12-thread row.

| | N = 1,000 | N = 5,000 |
| --- | --- | --- |
| light per-body update: `Vec` / `Query::iter_mut` | 0.6 / 1.2 | 3.0 / 4.3 |
| id-ordered roster gather via `IdIndex` / unordered iter + sort / `Vec` clone | 46 / 155 / 44 | 192 / 943 / 148 |
| 20 cross-body reads per body: roster binary search / `FxHashMap` → `Query::get` | 641 / 472 | 6,756 / 5,619 |
| "reflex-like" pass (200 reads per body), 1 thread: serial / `Vec` chunks / `par_iter_mut` | 7,025 / 6,767 / 6,578 | 85,476 / 85,789 / 82,738 |
| same, 12 threads (its serial: 6,010 / 88,421): `Vec` chunks / `par_iter_mut` | 974 / 934 | 6,913 / 7,633 |
| side-state write: `FxHashMap` / component | 2.9 / 1.4 | 8.7 / 4.3 |

Executor overhead for 40 trivial systems: 0.5 µs a run single-threaded, 20–24 µs multi-threaded.

What the numbers say:
- **Queries cost nothing measurable against a dense `Vec`** in the hot loops. `par_iter_mut` scales
  like today's `par.rs` chunks: 6.4× at 12 threads under load.
- Cross-body reads by entity are as fast as the roster's binary search, or faster. Both are dominated
  by cache misses on 2 KB rows.
- **A dense resource still beats components** in four places:
  - the frozen roster: a parallel pass that holds `&mut Body` can't also read other bodies through the
    same query, and 1,620 read sites already read it;
  - the published view;
  - the live grid and window scratch (spatial, rebuilt per stage);
  - route graphs, scent, beacons, the larva field, clutches and the nest window, which are shared and
    not per body.
- **The real risks are structural, not per-query:**
  1. A sync point inside the bio leg would stall the water overlap. Hence spawn and despawn happen at
     the barrier, and `chain_ignore_deferred` is used if a stage ever gains Commands.
  2. The roster syncs while stages are mixed: bounded at about 0.3 ms a tick at 955 bodies, as above.
  3. `par_iter_mut` uses the global pool (determinism rule 5).
  4. Roster bandwidth grows with `Animal`'s 2 KB. If many syncs show in profiles, slim `HuntMemory` and
     `GutSeedLots` into sparse components (a later slice).

## 5. Slices

Every slice:
- branches from main, in its own worktree seeded with `scripts/seed-target.sh`;
- leaves main runnable;
- runs `cargo nextest run -p cubarium-voxel-fauna -p cubarium-voxel-sim` once (`timeout 270`);
- commits with explicit paths;
- is merged by the parent.

The standard checks:
- **C1, crate tests.**
- **C2, thread-count independence.** The static arena and a frozen-water world stepped 600 ticks at
  `threads=1` and `threads=12`, with `snapshot::encode` bytes equal (a foreground probe, ≤ 270 s).
  - The overlapped live tick isn't byte-compared, because the water's per-chunk folds reassociate
    across thread counts.
- **C3, liveness.** A `lab quick` wide-world smoke (`config/desktop/terrarium-wide.toml`, 10 sim-min)
  checking that animals move, eat and breed, every converted stage's counters are nonzero, and the
  ledgers conserve.
- **C4, profile.** `fauna:` profile lines, 1 vs 12 threads, on a founded wide world, plus a `load=` of
  the 512 checkpoint when one is compatible (FAUNA-PAR's probe).
- **C5, whole web.** A labd A/B against main: wide world, 8 seeds × 60 min, liveness at 5 min.
  - Founder counts, births, deaths, kills and conservation are compared qualitatively (bands overlap).
    Nothing is pinned.
  - It runs only at the two batch ends below, not per slice.
  - Each worker submits it and hands back; nobody waits.

The test-author pass runs once per phase, not per slice. Its targets are:
- 1 thread == N threads;
- roster == components at the end of the tick and at every mode switch;
- `IdIndex` sorted, and equal to the live set;
- each claim's tie rule;
- spawn and despawn only at the barrier;
- save → load → step equals step.

**Phase A: foundation (serial; starts the moment FAUNA-PAR merges; about half a day)**

- **S1a, STEP-SPLIT** (opus-medium, or Codex high; about 1.5 h).
  - Mechanical, no behaviour change.
  - `step.rs` (8k lines) becomes `step/{mod,begin,maintenance,field,windows,controllers,act,births,
    deaths}.rs`. `controllers` (:1704) is cut at the windows/observe boundary, so S3 and S6 don't share
    a file.
  - `lib.rs`'s `Fauna` fields are regrouped into blank-line blocks, one per owning slice, so S7a, S7b
    and S8 edit disjoint hunks.
  - Check: C1. The diff is pure moves (`git diff -M --stat`).
- **S1b, ECS-HOME** (opus-high; about 3–4 h).
  - Files:
    - `fauna/Cargo.toml`: `bevy_ecs` becomes a dependency; `parallel` enables `multi_threaded`.
    - `lib.rs`:
      - `Fauna` → `FaunaCore`, a `Resource`;
      - the new owner `Fauna { ecs }`, with `Deref`/`DerefMut` to the core (`DerefMut` marks the roster
        ahead), and manual `Clone`, `Debug` and serde through the core;
      - owner constructors (`new`, `decode`) and the `step*` / `begin_tick` / `read_tick` /
        `finish_tick` drivers.
    - New `ecs.rs`: `AnimalId`, `Body`, `IdIndex`, `RosterSync`, gather and scatter, and the
      `SystemState` cache.
    - A crate-wide rename of `&mut Fauna`/`&Fauna` in internal signatures to `FaunaCore`. Tests mostly
      compile unchanged: `&mut Fauna` coerces through `DerefMut`.
    - `own.rs`: the `Deref` target and the claim type become `FaunaCore`.
    - `snapshot.rs`: through the owner, with no bump.
    - `cubarium-voxel-sim/src/lib.rs`: `Sim` holds the owner and its world, `FaunaLayer` is removed,
      the bio systems take `ResMut<FaunaCore>` and the body query, and the barrier gets its sync hook.
  - **Template port:** `heal` in component mode, with `par_iter_mut`, the sync and the driver. Phase B
    copies it.
  - Every other stage stays in roster mode, so behaviour is today's.
  - Check: C1, C2, C3, C4. Sync overhead should be ≤ 1 ms a tick at about 955 bodies.

**Phase B: stage ports (5 workers in parallel after S1b merges; about 4–6 h each; then batch census
C5, end of day 1)**

Each worker:
- moves its stages to component mode;
- routes its cross-body and shared writes as claims;
- lists every same-tick ordering change and what it could visibly do, in its commit message.

They all run opus-high, because every one is concurrency-shaped. Shared files are touched only in
disjoint functions; workers rebase on merge, in the order S2, S6, S3, S4, S5.

- **S2, MAINT.**
  - Files: `step/begin.rs`, `step/maintenance.rs`, `nurse.rs`, `pack.rs` (`upkeep` and `renew_dens`
    only), `glider.rs` (`void_gut_seeds`), `rhythm.rs`, `sleep.rs`.
  - Ordering changes to list:
    - nurse and riders read the partner as at the stage's start;
    - deposits land in id order.
- **S6, SENSES.**
  - Files: `step/field.rs`, `step/windows.rs`, `senses.rs`, `scent.rs`, `live_grid.rs`,
    `perception.rs`, `light.rs` (windows part), `observe_v3.rs`.
  - Builds from the roster into resources. The field update can run beside the observe pass, which
    touches disjoint resources.
- **S3, RULES.**
  - Files: `step/controllers.rs`, `own.rs`, `controller.rs`, `intent.rs`, and the rule modules
    FAUNA-PAR converted (`rove.rs`, `jump.rs`, ...), except `pack.rs`'s upkeep.
  - Observe and answer become `par_iter_mut` over `(&Body, &mut Brain)`, with `FounderControllers` →
    `Brain`.
  - The rules: `Own` over `Mut<Body>`, with claims and bails as in §2.
- **S4, ACT.**
  - Files: `step/act.rs`, `flight.rs`, `kick.rs`, `vigil.rs`, `groom.rs`, `hunt.rs` (the strike
    parts).
  - Motion runs in parallel; feeding, hits and kicks are applied serially in id order.
  - Ordering change to list: strike capsules and avoidance read prey and neighbours where they stood at
    the act's start, not after earlier bodies moved.
- **S5, LIFE.**
  - Files: `step/births.rs`, `step/deaths.rs`, `colony.rs` (anchored bodies become `With<Anchor>`
    filters), `larva.rs` hooks, and the sim's barrier.
  - Pending spawns and despawns are applied at `Settle`, and `IdIndex` is maintained there.
  - Ordering change to list: a newborn becomes an entity at the barrier, so that tick's deaths and
    burr passes skip it.
- After the five merge: C5 (the A/B, 8 seeds × 60 min), submitted and handed back.

**Phase C: data home (day 2 morning; S7a ‖ S7b ‖ S9, then S8)**

- **S7a, SIDE-COMPONENTS-1** (opus-medium).
  - FAUNA-PAR's 22 `Side` maps become components. `side!` reads them, and `Own` holds
    `Mut<..>` instead of slots.
  - The death-prune code for those maps goes.
  - **Schema 95**: per-body save records, and owner `Clone` through the component table.
  - Tests' `fauna.percepts.get(&id)` and similar calls become `fauna.side::<Percept>(id)` (93 percept
    sites, about 120 others).
- **S7b, SIDE-COMPONENTS-2** (opus-medium; rebases on S7a's table).
  - The remaining 18 maps (§1), including `hounds` (37 code and 53 test sites).
- **S8, ROSTER-RO and CORE-SPLIT** (opus-medium; after S7a and S7b).
  - `animals` moves out of `FaunaCore` into a read-only `Roster`.
  - `FaunaCore` splits into `FaunaConfig`, `Ledger` with the tallies (written only in apply systems)
    and the caches.
  - Test body writes (103 field writes, 69 push/`iter_mut`) become `fauna.body_mut(id)` or
    `place_body`.
  - Roster mode is deleted. Every stage is in component mode by then.
  - Check: C1, C2, C3, C4. Then C5 again (end of day 2).
- **S9, COLONY-SLOT** (opus-medium; parallel with S7a and S7b; touches the sim's `lib.rs` sets and a
  new crate only).
  - A new `crates/cubarium-voxel-colony` holds `Colonist { colony: u64 }`, `Job`, `Carry` and `Needs`
    components and the colony resources (items, stores, buildings, claims), as the roadmap §4 plans.
  - `TickPhase::Colony` sits between the bio reads and the bio finish: colonists' jobs set their held
    actions after the controllers decide and before the act.
  - **Placeholder colonist**: a dev op `make_colonist(id)` puts `Colonist` on an existing founder body,
    which keeps its lineage's body and rules. Its colony components save and load with it, and a no-op
    colony system reads it.
  - Real colonists are a later lineage (roadmap Q1); they slot into the same place.
  - Check: C1 plus a save → load round trip with a colonist.

**Parallel groups:**
- A is serial: S1a, then S1b.
- B runs S2, S6, S3, S4 and S5 together.
- C runs S7a ‖ S7b ‖ S9, then S8.

In worker time: about 5 h for A, about 6 h for B's longest slice, and about 4 + 3 h for C. That fits
two days with up to five workers live, plus the parent's merges and the two C5 runs.

**What blocks S1a:**
- FAUNA-PAR merging. Its rule reshape is still uncommitted in its tree, and S1a's file split would
  collide with it.
- Nothing else touches the fauna crate or the sim's `lib.rs`: no other branch ahead of main touches
  them (checked 2026-10-20).

## 6. Open questions

None for Wrysk. The engineering calls taken here, so they can be challenged:
- `Body` is one component, whole.
- The roster stays as a frozen dense view.
- The bio leg stays three systems, with stage functions over declared bundles.
- Spawn and despawn happen at the barrier.
- Claims stay closures, applied in roster mode until S8.
- Side maps move last.
- A colonist is an animal entity plus colony components.
