# Cubarium

A persistent artificial ecosystem for a 64×64 LED cube and, first, a local
desktop display. One shared 3D voxel world with terrain, free water and a small
plant and animal community whose changes have physical causes.

The GPU renderer uses wgpu and hand-written WGSL shaders, the only shader source: edit
`crates/cubarium-gpu/shaders/*.wgsl` (shared code is imported with `// #import`; see
`crates/cubarium-gpu/src/wgpu_backend/shader.rs`). The merged migration
includes desktop presentation, Godot readback and async
pipeline warming. See the [renderer handoff](design/handoffs/wgpu-renderer-2026-10-11.md)
for verification and platform limits.

## Current implementation (2026-10-31)

The Godot app in `game/` hosts the Rust world renderer through
`cubarium-godot` and the session API. The voxel simulation lives in
`cubarium-voxel`, `cubarium-voxel-flora`, `cubarium-voxel-fauna`,
`cubarium-voxel-colony` and `cubarium-voxel-sim`; colony jobs and terrain
edits are implemented alongside the ambient ecosystem. `scripts/run-game.sh`
launches the app; `scripts/run-voxel.sh` launches the standalone development view.
The older cube and Tachyon launchers remain in the tree; their dated deployment
notes do not establish what is running on those devices today.

The sim runs at 20 Hz. Its default schedule overlaps water with biology reading
the previous water state, then settles transfers and commits colony edits.
Water has virtual pipes, film retention and sleeping columns; see
[water](design/water.md) for the current rules and defaults. Builds and study
jobs use [labd](design/lab-daemon.md) under the [working policy](WORKING_POLICY.md).

## Planning and historical milestones

The September rebuild started with a shallow **voxel ringworld**, developed and
tested locally first. The
[terrain and ecosystem proposal](design/terrain-and-ecosystem-proposal-2026-09-16.md)
records that planning direction. The
[ecological-niches reconsideration](design/ecological-niches-reconsideration-2026-09-15.md),
the [theoretical biosphere](design/theoretical-biosphere-2026-09-16.md) and the
[voxel ecological sketch](design/voxel-ecology-sketch-2026-09-16.md) sketch the
community. The [game roadmap](design/game-roadmap-2026-09-16.md) is a
lower-priority product exploration.

Priority in that September plan: the ambient display came first, the
[senses design](design/handoffs/voxel-senses-handoff-2026-09-18.md) runs alongside
it, and game mode waits. `design_status` still marks all of this `leaning` or
`exploration`; nothing here promotes a proposal to a decision.

Voxel sensing phases one and two were completed in September. The
bounded pipeline now has honest Stage-A starts, two-patch Stage-B arenas,
recurrent-policy ablations, deterministic baselines and a fed evolutionary
search. Stage A meets its target for both founders; Stage B does so for the
browser but not the blind founder. The first phase-three diagnostic, through
commit `ee607a2`, halves the initial Stage-B resource, balances the held-out
signed offsets and adds a fixed blind offset sweep. The smaller patch made the
browser deplete it in 7/8 held-out trials, but neither founder reacquired the
successor patch in any held-out trial. This closes the timing hypothesis: the
next bounded sensing package needs to train the post-depletion transition, not
merely shorten the first feeding leg. This remains a narrow sensing result; it
does not establish broader ecology or production readiness.

Voxel terrain, water and the first plants and animals live in the
`crates/cubarium-voxel*` crates. The round briefs under `design/handoffs/` and
the dated notes under `design/7_Research/` record what each round established.
Start with [design/README.md](design/README.md) for the current map,
[design/handoffs/README.md](design/handoffs/README.md) for the dated handoff index, and
[design/backlog.md](design/backlog.md) for deferred features.

## Run it

Every lineage runs its heuristic by default. Use `--founder-policy LINEAGE=FILE`
(or `policy=LINEAGE=FILE` in the census) to supply a trained policy explicitly.
The legacy `--founder-heuristic` / `heuristic` selections remain accepted as no-ops.

Local GPU window (seeded example habitat by default; `--empty` for the bare
world):

```sh
./scripts/run-voxel.sh
```

The Stage 1 development view uses 0.125 m voxels, clustered planting and varied
starting sizes. Plant geometry is converted from the 0.25 m reference scale;
animal motion and sensing retain metre-based dimensions. Organism face details
are defined in the shared appearance layer and consumed by both CPU and GPU.
The explicit sensing arenas retain their original 0.25 m layouts.

Loopback viewer without a GPU window:

```sh
./scripts/run-voxel.sh --sink web --web-port 7393
```

### Save the world

Any `cubarium voxel` run saves its whole world — terrain, water, plants and
animals — on demand, with or without a state directory:

- stdin: `save [DIR]`. Without `DIR` it writes `saves/<YYYYMMDD-HHMMSS>-t<tick>/`
  under the working directory. `save-terrain PATH` writes the terrain and water
  alone, as `w` used to.
- signal, for the user services with no stdin:
  `systemctl --user kill -s USR1 cubarium` or `kill -USR1 <pid>`. It saves to the
  default directory.
- the development window: Ctrl+S.

The save is written off the frame. A request while the last save is still
writing is refused on stderr; ask again. Resume with
`cubarium voxel --load saves/<dir>`.

The older cube display: `./scripts/run-cube.sh` builds this checkout and drives
the physical cube plus the shared viewer on port 7393. It is a development
launcher, not a frozen release. Old captures and duplicate build trees are
disposable; source history belongs in Git.

## The Tachyon panel

The repository retains support for a shelf piece on the Tachyon's 1080×1920 panel.
[docs/tachyon.md](docs/tachyon.md) records the legacy installation: the privilege
split between `cube-screen-shim` and `cubarium`, resume rules, the
`CUBARIUM_EXTRA_ARGS` look knob, and the `ssh -L` tunnel for the loopback
viewer. The panel is a live rendering target; the scripts are
`scripts/tachyon-deploy.sh`, `scripts/tachyon-install.sh` and
`scripts/tachyon-status.sh`, with the unit and config under `config/tachyon/`.

## Design authority

[design/0_Canon/README.md](design/0_Canon/README.md) and the
[decision ledger](design/0_Canon/DECISIONS.md) bind; a detailed proposal is not
an accepted decision. Dated material under `design/7_Research/` is evidence of
its date and never a current task list. Working preferences are recorded in
[WORKING_POLICY.md](WORKING_POLICY.md), and agent instructions in
[AGENTS.md](AGENTS.md). The art direction is
[design/art-direction/Cubarium_Art_Direction_v0.1.md](design/art-direction/Cubarium_Art_Direction_v0.1.md).
