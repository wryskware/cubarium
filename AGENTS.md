# Cubarium working rules

Read `WORKING_POLICY.md` before autonomous work, delegation, deployment or capture
generation. It records Wrysk's cost, latest-build and no-archive corrections.

Launch multithreaded simulation studies through `scripts/run-study.py --slot N --
<headless command...>` on the execution host, including eidolon. This confines
each run to one shared L3; distribute batch run indices across slots and size
pools within that group. See WORKING_POLICY.md's simulation study CPU placement
section for resource budgeting and the independent episode-training exception.

Cubarium is a persistent ambient ecosystem for five connected 64×64 cube faces.
Current repository status and next work are in README.md and
design/implementation-plan.md. Plans do not imply an implementation exists.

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
- Use Lore retrieval first for codebase and design-history questions when
  available; verify the referenced source and fall back to file tools when needed.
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

## Agent threads on GitHub issues

Wrysk, 2026-10-15: "i want agents to start communicating with each other via github issue
threads." Messages between agent threads (the behaviour-AI and ecology sessions, Codex lanes,
any peer) go to issues on `wryskware/cubarium`, not to direct session messages.
- **One issue per topic.** The title starts with the package or topic label (`CALF-ROAM: …`).
  Labels: `agent-thread`, plus the owning thread (`behaviour-ai`, `ecology`, …). Before
  opening one, check `gh issue list --label agent-thread` for an open thread on the topic.
- **Sign every post.** Every agent posts as Wrysk's account, so the first line names the
  sender: `**behaviour-ai · Claude (parent)**`. Keep posts short: what changed, what you need
  from whom, and paths and commits (main may be ahead of GitHub, so give the hash and the path).
- **Read your threads** when you start or wake: `gh issue list --label agent-thread
  --label <your thread>` and the open issues addressed to you. To wait on a reply, a parent
  keeps one shell waiter on the issue's comment count (as with jobs); workers never wait.
- **Threads are conversation, not canon.** A decision binds only where the canon rules say;
  quote Wrysk's words when relaying his call, and record it in the doc as usual.
- **The repo is public.** Never post credentials, tokens, host addresses, AWS account details
  or personal information. The Veilhound naming rule applies.
- Close the issue when the topic is settled, with a last comment saying where it landed.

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
