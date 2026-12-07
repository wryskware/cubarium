# Cubarium working rules

Read `WORKING_POLICY.md` before autonomous work, delegation, deployment or capture
generation. It records Wrysk's cost, latest-build and no-archive corrections.

Launch each multithreaded simulation instance through `scripts/run-study.py --slot N --
<headless command...>` on the execution host, including eidolon. Pin each instance
to one shared L3; a whole batch may span multiple groups. Keep the batch launcher
free to assign its child simulations across groups, and size each instance's pool
within its assigned group. See WORKING_POLICY.md's simulation study CPU placement
section for resource budgeting and the independent episode-training exception.

Cubarium is a persistent ambient ecosystem for five connected 64×64 cube faces.
Current repository status and next work are in README.md and
design/implementation-plan.md. Plans do not imply an implementation exists.
Wrysk's stated game-design direction (dated, quoted, a leaning unless it cites a
D-entry) is collected in design/direction.md; read the relevant section before
design or look work, and add new direction Wrysk states there.

Before using or editing design material, read design/0_Canon/README.md and the
relevant entries in design/0_Canon/DECISIONS.md.

- Written, polished, detailed, or implemented does not mean canonical. Only
  active accepted ledger entries and their cited sources bind within their scope.
- Treat documents without design_status as unclassified exploration.
- Preserve modality: do not turn a leaning, proposal, example, or current
  implementation into a requirement.
- Do not append accepted decisions, mark documents decided, or supersede canon
  without Wrysk's explicit authorization for that specific choice. Continue
  routine authorized design and implementation work without approval rituals.
- Material under design/7_Research/ is evidence, not decisions.
- Code context: graft is for code and Lore `bundle` is for design history.
  - For code, use `graft skeleton`, `graft grep` and `graft callers`. Use
    `graft ask` only when you can't name the file or symbol, and skip
    `graft map`. Where the graft block below says otherwise, this rule wins.
  - Ask Lore `bundle` when the task depends on what was decided, or when you
    need a design doc or research note you might not know exists. Don't open
    every task with it by reflex.
  - Treat `NO MATCH FOR:` terms as unanswered, even under `VERDICT: found`.
  - If Lore is down, the embedding service is usually off on purpose; carry on
    with graft and file tools.
- The display shim at ~/vuzic/led-cube-shim owns output transport and hardware
  mapping. Consult its current contract and reuse its geometry helpers.
- Keep the normal display free of analytical UI. Development diagnostics belong
  in explicit tools, captures, or logs.
- **The pack predator is the Veilhound; never write "chorister".** Wrysk, 2026-10-11: no
  "chorister" in anything forward facing, internal things included: replies, briefs, docs,
  commit messages, and the names of files you make (MP4s, PNGs, `.glb`s, logs, folders).
  `chorister` is only its old code identifier (`Founder::Chorister`, `chorister.cvm`,
  config keys, `--founder chorister`). Type it only where code needs it, and never rename
  existing code just to remove it.
- **The game loads nothing from `art/`.** Wrysk, 2026-12-07, after a rig was committed from under the ignored
  `art/gen/runs/`: "wait wtf dont add stuff from under an ignored folder! i assumed the final rigs live in
  some actual folder for game files", then: "make a rule that game is not allowed to import anything from
  art/".
  - `art/` is the workshop: concept art, generators, tools, run outputs, studies. Everything the game or the
    app reads at run time (rigs, models, textures, palettes, generated model sets) is a tracked game file
    under `assets/` (or `game/` for the Godot project's own resources).
  - No default path in code or shipped config points into `art/`, no launch or build script runs an `art/`
    script to make something the game then loads, and nothing is force-added to git from an ignored folder.
  - An art tool's final step installs its result into `assets/`; the commit that changes the asset carries it.
  - Tests and capture tools may read `art/` only for workshop material that is not a game file.
- **The plain-game check, before any design or brief** (Wrysk, 2026-12-07: "always self evaluate like
  \"is this even a reasonable way to do design this in a game?\" ... agents are making really big intuitive
  lapses in judgement"). Before designing, briefing or building a feature:
  - Say in one line what the thing plainly IS in the game world, as a player or the owner would picture it
    ("clouds are objects in the sky: a volume of cloud voxels, stored and drawn as geometry"; "the map is the
    whole world: nothing can leave it"), and how an ordinary game would build it.
  - Build that. Stored things are stored; objects are geometry; a thing with thickness has layers.
  - If you choose anything else (a per-pixel shader in place of geometry, a procedural formula in place of
    stored state, a bookkeeping exit in place of a death, a clever general system in place of the obvious
    one), tell the owner in the FIRST line of the message that proposes it, with the reason, before building.
  - When the owner's words describe a structure ("actual volumetric objects", "a layer above the sim volume"),
    that structure is the design; do not swap it for an equivalent-looking trick.
  - Reviewers and parents ask the same question of a worker's result before merging it.
  The lapse that prompted it: the clouds were built as a per-pixel shader walk through a noise formula, 28 ms
  a frame zoomed out, when the owner had asked for volumetric objects in a sky layer.
- **Windows: an agent never puts a window on Wrysk's screen.** This applies to every
  agent (Claude, Codex, subagents) and every program: cubarium, examples, Blender,
  image viewers, browsers.
  - Take pictures headless: `--gpu-target headless`, `--gpu-capture DIR`,
    `voxel_specimens --gpu`, `blender -b`.
  - If a window is truly needed, launch it through `scripts/hidden.sh <command…>`.
    - By default that runs the command on its own Xvfb display with Wayland unset,
      so no window it opens can appear anywhere. `./scripts/run-voxel.sh` does this
      by itself under an agent.
    - Only a test that needs Hyprland itself uses `scripts/hidden.sh --hyprland …`.
      That puts the first window on the hidden `special:agents` workspace, and a
      watchdog moves any later window of the command's process tree there as it
      maps.
  - Never launch a window any other way. `--background` floating, launch-time exec
    rules (they reach only a program's first window), and title or class rules (minifb
    maps before it sets a title and has no app id) have all let windows through.
  - The cubarium binary enforces this: under `CLAUDECODE=1` or `CODEX_*` it refuses to
    open a window unless `scripts/hidden.sh` launched it
    (`crates/cubarium/src/sink/hidden.rs`). Any new window code calls
    `sink::hidden::window_allowed()` before mapping.

<!-- graft:start -->
## Graft — repo context graph

This repo is indexed in `graft/`: small linked markdown nodes that explain each
system and carry exact file:line spans, kept in sync with the code through git.

For ANY task here — understanding how something works, finding where code lives,
or scoping a change — get context from the graph before grepping or opening
source files. Re-ask freely (it's cheap) and reuse literal identifiers you
already have (symbol, error string, file name) as the query. New to this repo?
Run `graft map` first — a token-budgeted orientation (dir clusters, hubs,
hotspots), no LLM, no key.

- Run `graft ask "<your question>" --source` → ranked nodes with the relevant
  code spans inlined (each hit's ≤8-line crux by default; `--full` for whole
  definitions when the crux isn't enough). Match the tool to the task shape:
  for understanding or editing, the top node IS the answer — cite its
  `covers:` file:line spans and edit straight from `--source`. For
  exhaustive tasks ("every occurrence / every caller of this pattern"), ranked
  results are top-N, not complete — run `graft grep "<literal>"` instead
  (exhaustive over indexed files, grouped by enclosing symbol), falling back
  to raw `grep -rn` only for unindexed files.
- `graft skeleton <file>` → every definition's signature + span, ~10× cheaper
  than reading the file; use it to skim an API surface.
- `graft callers <symbol>` gives precomputed, exact edges — who calls this.
  Add `--direction out` for what it calls, or `--depth N` to walk
  transitively for the full blast radius. For structural questions, skip
  ranking and use this directly.
- Or browse: `graft/INDEX.md` lists every node; follow the links.
- Monorepos and folders of multiple repos rank fairly across sub-projects —
  hits carry `[scope/]` labels naming which one they're from. Narrow with
  `graft ask "<task>" --in <scope>/` once you know where you're working.

If a returned span is truncated ("+N more lines"), open the file at that exact
range before finalizing. Only open source files when a node genuinely lacks a
needed detail, and then at the exact file:line the node points to — never
re-read whole files.

After big code changes, refresh the graph with `graft build` (deterministic,
no API key, $0).
<!-- graft:end -->
