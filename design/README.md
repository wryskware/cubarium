---
design_status: leaning
last_reviewed: 2026-09-18
decision_refs: []
---

# Cubarium design map

A thin index, not a decision. Authority is
[canon](0_Canon/README.md) and the [ledger](0_Canon/DECISIONS.md); plans below
are `leaning` or `exploration` unless a ledger entry says otherwise. Dated
material under [7_Research](7_Research/) is evidence of its date, never a current
task list.

## Current (voxel)

- [Root README](../README.md) — current implementation and launchers: the Godot
  app hosts the Rust renderer and session, with voxel ecology and colony systems.
- [Water](water.md) — current voxel water rules and defaults, followed by the
  legacy flat-world design.
- [Colony](colony.md) — Wrysk's direction for colonists, food, jobs, buildings,
  water and the first demo, moved from `direction.md`.
- [The Veilhound](veilhound.md) — the pack hunter's rules: pack odour, kin and
  pairing, dens and litters, breeding after the dry season, hunting and feeding,
  meetings between packs, pups and arrival.
- [Ecology balance](ecology-balance.md) — how the living world is balanced:
  principles, the clocks, populations and carrying capacity, meals and reserves,
  per-species calls, failure scenarios as design targets.
- [Game pillars and setting](game-pillars.md) — what the game is (subtlety, the
  world rewards watching), what sells it, the asteroid belt and the Core.
- [World and terrain](world-and-terrain.md) — the shape of the world (torus and
  strip), map types and landforms, how terrain is made, exposed rock, founding
  and scale.
- [Weather and the year](weather-and-year.md) — the weather, clouds as objects in
  the sky, the dry season's quiet arrival, the Core's cycle, how the season and
  the year show, and the horizon.
- [Sim speed](sim-speed.md) — the 20-tick budget, what may change for speed,
  plant and water stepping, running the world at 3x.
- [Saves and the app](saves-and-app.md) — exact save-and-load, no loaders for
  stale worlds, quitting, the Map Editor's behaviour.
- [Fauna](fauna.md) — the animals: motion, senses, rhythms, defence and hunts,
  young, thirst, rules and temperament, bonded groups and territory, dead
  bodies, and the bellwing, the rimling and the skewgaze.
- [Flora](flora.md) — the plants: succession, springturf, fungi, latticevine,
  flowers and fruit, glassfilm, the ground cover looks and grass wind.
- [Renderer look](renderer-look.md) — how the world is drawn: architecture
  (D-0005), frame-rate targets, antialiasing, shadows, relaxed exactness, the
  low-graphics mode, the camera's look and effects.
- [UI design language](ui/design-language.md) — the interface look (D-0006) and
  the layout picks for every screen; [the interface in play](ui/in-play.md) —
  the top bar, weather readout, picking and the camera.
- [labd](lab-daemon.md) — job tooling; operator examples in
  [scripts/lab/README.md](../scripts/lab/README.md).
- [Colony roadmap](colony-sim-roadmap-2026-10-19.md) — later planning context;
  a roadmap entry does not establish implementation.

## September voxel planning

- [Terrain and ecosystem proposal](terrain-and-ecosystem-proposal-2026-09-16.md)
  — original planning document: shallow voxel ringworld first, cube/panel later.
- [Terrain generation across scales](terrain-generation-plan-2026-09-21.md)
  — proposed staged noise, erosion, settled water, habitat-aware founders,
  regional patch selection and larger live worlds with pan/zoom.
- [Ecological-niches reconsideration](ecological-niches-reconsideration-2026-09-15.md)
  — food identity, paid growth, specialization with a cost.
- [Theoretical biosphere](theoretical-biosphere-2026-09-16.md) and the
  [voxel ecological sketch](voxel-ecology-sketch-2026-09-16.md) — candidate
  community and the terrain fields it needs.
- [Game roadmap](game-roadmap-2026-09-16.md) — product exploration, lower
  priority than the ambient display.
- [Ecology v1 contract](ecology-v1-contract.md) — the stand/propagule contract
  the voxel community extends off the five-face surface.

## Canon

- [Canon rules](0_Canon/README.md) and [decision ledger](0_Canon/DECISIONS.md).
- [Owner's brief](brief.md) — the accepted requirements source (D-0002).
- [Agent-instructions record](agent-instructions-proposal.md) — D-0003.

## Art direction

- [Cubarium Art Direction v0.1](art-direction/Cubarium_Art_Direction_v0.1.md) is
  the art direction; every brief that touches look cites it.
- [Game-art workflow](game-art-workflow.md) — the Godot authoring/bake pipeline.

## Handoffs and deferred work

- [Handoffs and progress](handoffs/README.md) — September handoff index; dated
  briefs describe their own checkpoints, not today's task queue.
- [Senses handoff](handoffs/voxel-senses-handoff-2026-09-18.md) — Wrysk's own
  senses thread.
- [Cheap-lane chores](handoffs/cheap-lane-chores-2026-09-18.md).
- [Voxel-era backlog](handoffs/voxel-era-backlog-2026-09-18.md) — the open
  questions carried out of the flat-era briefs.
- [Backlog](backlog.md) — deferred features and knobs (GitHub issues).

## Evidence

- [7_Research/](7_Research/) — dated experiment and review notes. The voxel
  notes and the ecology-v1 results the proposal cites are the live ones; older
  notes are history recorded in Git.
- Recurrent/sensing prior art: [interface contract](recurrent-interface-contract.md),
  [recurrent organism plan](recurrent-organism-plan.md), [evolution](evolution.md),
  [fauna-v2](fauna-v2.md).

## Older substrate design (reference)

The flat/stratified design notes below predate the voxel rebuild. They are kept
where later documents still cite them or their reasoning carries; Git holds the
rest.

- [Flat-world plan](flat-world-plan-2026-09-16.md), [landscape plan](landscape-plan-2026-09-16.md)
- [Stratified world](stratified-world.md), [surface topology](surface-topology.md)
- [M2 world spec](m2-world-spec.md), [experiments](experiments.md)
- [Architecture](architecture.md), [appearance](appearance.md), [environmental inputs](environmental-inputs.md)
- [Apex dormancy plan](apex-dormancy-plan.md), [ecology-search plan](ecology-search-plan.md),
  [movement and foraging plan](movement-and-foraging-plan.md)
- [Implementation plan](implementation-plan.md) — superseded; see the note at its head.
