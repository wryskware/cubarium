# Cubarium working rules

Read `WORKING_POLICY.md` before autonomous work, delegation, deployment or capture
generation: it is the one home for project working rules.

Every sim, test, build and capture runs through labd: see WORKING_POLICY.md "Jobs go through labd".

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
    `graft map`.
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
- **The game loads nothing from `art/`.** Wrysk, 2026-12-07: "make a rule that game is not allowed to import
  anything from art/".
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
  - Never launch a window any other way (`--background` floating, exec rules and
    title or class rules have all let windows through).
  - The cubarium binary enforces this: under `CLAUDECODE=1` or `CODEX_*` it refuses to
    open a window unless `scripts/hidden.sh` launched it
    (`crates/cubarium/src/sink/hidden.rs`). Any new window code calls
    `sink::hidden::window_allowed()` before mapping.
