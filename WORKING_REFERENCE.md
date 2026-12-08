# Working reference

Facts for doing the work: commands, paths and tools. The rules are in [AGENTS.md](AGENTS.md) and
[WORKING_POLICY.md](WORKING_POLICY.md); nothing here adds one. Read the section for the thing you are about to do.

## Builds and tests

- Run every cargo command as `/build/cubarium-tools/cargo-slot.sh cargo <...>`. It runs the command as a labd
  quick job, waits, prints the output and returns the exit code. The script's header documents the rest.
  - The whole call stays under 270 s. Exit 124 means it was cut off at 255 s: a build keeps what it compiled, so
    run it again. Exit 75 means labd did not start it within 120 s; the message says why.
  - `cargo check`, `clippy` and CPU-only tests run on eidolon first, from a synced mirror of your tree with your
    uncommitted edits. `cargo build`, `--no-run`, `cargo bench`, `bash -c` chains and any command that names an
    absolute path stay on the desktop in your tree.
  - `SLOT_REMOTE=0` forces the desktop. `SLOT_FETCH="relative/path ..."` brings home files a remote run wrote.
    `SLOT_GPU=none` marks unit tests of a GPU package that open no device.
- `lab quick [--name N] [--threads T] [--mem-gb G] -- CMD...` runs any other check of a few minutes in your tree.
  labd stops it at 15 minutes.
- Build and test the narrowest thing: `-p <crate>`, a test filter. A GPU package's `cargo nextest run` needs
  `--lib --tests`, or it builds about a hundred examples that no test runs.
- Merge checks: `scripts/merge-checks/submit.py <sha> --name X --only suite,ws,rtx,release[,render,water,godot]`
  (`scripts/merge-checks/README.md`). The render check costs about 6 to 10 card minutes warm and about an hour
  cold; it is for merges that touch the renderer, and the script prints its estimate first.
- Agent builds run with 4 jobs at idle priority. Cargo hooks from `scripts/host/install-cargo-hooks.sh` apply this
  whenever `CLAUDECODE`, `CODEX_*` or `LABD_TASK` is set, so leave those set and pass no larger `-j`. Dev builds
  carry line tables only.
- `cargo fmt` is not used here. There is no rustfmt.toml, and one run reformats over a hundred files.

## Jobs (labd)

`scripts/lab/lab`, installed as `lab`, is the job service. It places each job on the desktop, eidolon, wardian,
vesper, space-puter or an approved EC2 host. Full mechanics: `scripts/lab/README.md`. Design:
`design/lab-daemon.md`.

- **Write and submit.** Copy `scripts/lab/templates/job.toml` (or `capture-job.toml`, `timing-job.toml`) to
  `/build/scratch/<label>/job.toml`. Fill `tree` (a committed worktree), `files` (every input outside the tree:
  saves, configs, the job's own script, each read as `"$LAB_FILES/NAME"`), `argv`, `threads`, `mem_gb`, `est_h`,
  and `gpu = true` with `vram_gb` if it opens a device. Outputs go under `"$LAB_OUT"`. `lab submit job.toml` prints
  the job id on the first line, then where and when the job will start. `lab submit --dry-run` checks a spec
  without submitting it.
- **Any machine.** A job states what it needs, not where it runs: no `hosts`, no `local_only`, no literal `/build`
  or `/home` path. labd refuses a job that only one machine could run and says what to change. Only a timing names
  a host or a card (`timing`, `same_host`). A job that truly needs one machine says `confine = "allow"` and
  `why = "..."`. CPU work that "waits on desktop" in the placement line is still tied there by its spec.
- **Memory.** Ask for the measured peak plus headroom. Wardian takes 14 GB, vesper 24, eidolon 58.
- **Watching.** `lab wait --job ID` returns 0 when the job is done, 2 when it failed, and 3 on a `stuck`,
  `overrun`, `idle` or `test-failed` event. `lab wait --any-new --no-quick` waits for any job. `lab status` shows
  each waiting task's time and reason. In a Claude session the `labd-watch` mod tells the submitting session when
  a job is stuck or has ended (`/labd` lists them). On an event, read the job's log and cancel the job if the rest
  no longer matters. `lab` is never wrapped in `timeout`.
- **Short jobs behind long ones.** A check with `est_h` of 2 or less may take `preempt = true` and a higher
  `priority` (`lab priority JOB N --preempt` once it is queued).
- **Timings.** Compare arms inside one timing job (base, tip, base, from built artifacts): the desktop's two L3
  groups differ (96 MB and 32 MB), so two separate jobs do not compare. labd refuses a whole-machine timing that
  would wait more than an hour for its host, and says who holds the host: submit later, name the free host it
  names, or accept the wait with `wait = "allow"`. Sim tick timings run on eidolon
  (`scripts/sim-bench/submit.py`); eidolon runs water on the CPU, so compare arms within one run. Renderer frame
  timings need the 5090.
- **A/B runs** of main against a branch are a lab `ab` job. Each arm names its tree; `expect` lists the keys the
  parameter diff must show, and `expect_metric` stops the job early if the arms give identical results. Ecology
  A/Bs fork from the saved-start library: `start_library = { ages = [240, 720] }` (`lab library` lists the saves).
- **Cache placement.** A multithreaded sim instance stays inside one L3 group. A one-instance task asks
  `l3 = true` (at most 12 threads on the desktop). A batch launcher pins each child with
  `scripts/run-study.py --slot N -- <command...>` (`--list` shows the topology).
- **Test jobs and cards.** `lab submit` refuses a test job that would hold a card for a whole-workspace suite or
  for more than an hour. Device tests go in their own job (`-p <crate> --lib --tests`), the rest with
  `gpu = false`.
- **EC2.** `lab approve ec2 ID --max-hours H --max-usd D` records Wrysk's go for a launch. labd takes the host
  down when the queue drains, so put queued follow-ups on a paid host while it is still up.
- **Traps.**
  - A `command` job's top-level `"commit"` pins nothing: the job runs in the tree as it is when the job starts.
    Give timing and test jobs a detached worktree of the commit, and write a new config file instead of adding
    fields to one a queued job will read.
  - With `out` set, labd looks for `done_marker` in `<out>/run/` and writes its own `<out>/summary.txt`. Use other
    names for your own markers and results.
  - `est_h` and `timeout_h` cover all stages. `lab estimate JOB --left H` extends a running task.
  - labd's snapshot cleanup can leave `.git/index.lock` in the main checkout. With no `git` process running it is
    safe to delete.
  - Census checkpoints (`world.bin`, `flora.bin`, `fauna.bin`) load as a save through links named
    `world-1.voxel`, `flora-1.bin`, `fauna-1.bin`.
  - Restarting `labd.service` after a merged labd change leaves running tasks running. Compare `lab status`
    before and after.

## Graphics cards

`gpu = true` with `vram_gb` (the peak) asks for any card. labd gives the first that can run the job now, and never
one that Wrysk's own programs are using. Through `cargo-slot.sh` a GPU command sets no `SLOT_GPU`.
`lab gpu status` and `/build/cubarium-tools/gpu-ok.sh` show which cards are open. `MESA_VK_DEVICE_SELECT` stays
unset: the shell's own value names the 5080.

| Card | Machine | What runs there |
| --- | --- | --- |
| RTX 5090, 32 GB | desktop | timings and heavy work; jobs that are not timings may share it (`gpu_share = true`) |
| RTX 5080, 16 GB | desktop | Wrysk's display and play card. labd uses it only while `/build/cubarium-tools/allow-5080` exists and the Godot app is closed: headless stills and captures up to 1440p, GPU unit tests, merge checks |
| RTX 3080 Ti, 16 GB | vesper | any-card jobs |
| RTX 3070, 8 GB | wardian | any-card jobs |
| RX 5600 XT | eidolon (lane `5600xt`) | basic renders only, no timings |

- Only timings, benches and jobs that need one card's feature (ray tracing, VRAM size) name a card:
  `gpu = "5090"`, `SLOT_GPU=5090`.
- A watchdog stops a task when its card has under 1.5 GiB free. labd requeues the task on any open card up to
  twice (never a timing); after that `lab revive JOB` runs it again.
- A kernel GPU fault is a note in the log. It holds no lane and refuses no task.
- ComfyUI and vLLM share the cards. labd asks an idle ComfyUI to unload when a task needs its memory; its queue is
  left alone.
- Vesper gives usable timings only in its Custom power mode: check with `razer-cli read power ac`, set with
  `razer-cli write power ac 4 3 2`. The mode resets on a reboot or on battery.

## Worktrees, scratch and drives

- New worktrees go in `/build/cubarium-worktrees/<label>`. Seed the target with
  `scripts/seed-target.sh <worktree> [--from <tree>]` (an instant snapshot) and remove the tree with
  `scripts/remove-worktree.sh <path|name> [--force]`. Each tree's `target` is a symlink to its own btrfs subvolume
  under `/build/targets/cubarium/`, which is why `cp -a target`, `git worktree move` and a bare
  `git worktree remove` each break it (`scripts/host/migrate-target-subvol.sh` converts an old plain target).
  labd's own cache is `/build/labd`.
- Remove a worktree as soon as its work is merged, parked or read: the branch keeps the work. Before removing it,
  copy out anything Wrysk was given a path to, and check `lab status` for a queued job that names the tree. A
  `.keep-worktree` file protects a tree you mean to keep.
- Scratch (save copies, run outputs, logs, anything over a few MB) goes in `/build/scratch/<label>/` and is deleted
  when the work merges. `/tmp` is a RAM disk that also holds the session scratchpad.
- Files kept past a worktree: evidence Wrysk was given a path to lives under
  `/home/wrysk/wryskware/cubarium/art/gen/runs/<topic>/`. Other untracked files worth keeping go to
  `/archive/keep/<project>/<YYYY-MM-DD>-<topic>/`. Anything that must not be lost goes in git.
- Space: `btrfs filesystem usage /build`. `du -x` skips the target subvolumes.
- `/build` and `/archive` are the project's drives. Other drives, and other projects' folders on `/build`, are
  not the project's to touch.

## The app and running worlds

- `scripts/run-game.sh` starts the Godot app on the display card. An agent runs the app only through
  `scripts/hidden.sh`.
- `/build/cubarium-tools/app-ext-build.sh OUT`, run as a labd job, rebuilds the app's extension from main. It
  refuses while the app is running. One extension build runs at a time. If main's `game/bin` is stale under a
  running app, give Wrysk the command.
- SIGTERM saves a running world before it exits. Autosaves write `<world> (autosave)` and leave the explicit save
  alone. Wrysk's saves are in `~/.local/share/godot/app_userdata/Cubarium/saves/`.
- Sim-only work (founding a world, advancing it, making a save) runs with `cubarium-world found|advance`, without
  Godot.
- `scripts/deploy.sh <host>` ships committed HEAD to another machine, builds there, installs and restarts. Host
  profiles: `config/hosts/<host>.env`. Hosts and lanes: `config/lab/hosts.toml`. Live state: `lab hosts`. Every
  machine is `<name>.local`.

## Windows

- Headless pictures: `--gpu-target headless`, `--gpu-capture DIR`, `voxel_specimens --gpu`, `blender -b`.
- `scripts/hidden.sh <command>` runs a program on its own Xvfb display with Wayland unset, so no window it opens
  can appear. `./scripts/run-voxel.sh` does this by itself under an agent.
- `scripts/hidden.sh --hyprland <command>` is for a test that needs Hyprland itself. It keeps every window of the
  command on the hidden `special:agents` workspace.
- The cubarium binary refuses to open a window under `CLAUDECODE=1` or `CODEX_*` unless `scripts/hidden.sh`
  launched it (`crates/cubarium/src/sink/hidden.rs`). New window code calls `sink::hidden::window_allowed()`
  before it maps a window.

## Pictures and films for Wrysk

- Motion is a real-time MP4, with comparisons side by side in one file (`hstack` or `xstack`):
  `ffmpeg -framerate FPS -i frame-%04d.png -c:v libx264 -preset slow -crf 12 -pix_fmt yuv444p -movflags +faststart out.mp4`.
  Wrysk plays them in mpv, which does not loop.
- A sheet's labels sit in a header band, at about 3 % of the sheet's height and at least 32 px on a 4x sheet.
- 3D models go out as `.glb` for Blender, from the `voxel_export` example. `scripts/blender/glb_scene.py` builds a
  ready `.blend`.
- Captures set `light.antialiasing = "four_samples"` (not the temporal resolve) at the app's default render scale,
  and are taken from the game's camera angle: a 45-degree pitch (`MAP_PITCH` in `game/world/world_view.gd`) or
  lower. Name the mode, the scale and the map in the label or the report. Anything that moves or has fine geometry
  also gets one flicker check at the lowest render scale a player can pick.
- Write them under `/home/wrysk/wryskware/cubarium/art/gen/runs/<topic>/` from the start, with short kebab-case
  names, and give Wrysk the full path.
- Iterate on a small, quick world. Before Wrysk picks a look or relies on a result, confirm it once on the kind of
  world they play, and say which map each picture is from.
- The fine models and rigs the app draws are in `assets/fine-models` and `assets/fine-rigs`. A capture that prints
  "the fine models are unavailable" is not the app's picture.

## Renderer

- New render features go in the render core (`crates/cubarium-gpu/src/wgpu_backend/render_core/`). Hosted
  renderers share one device (`warm::shared_gpu`).
- Shader rules that the RTX 3070's driver needs: a single exit for functions that return a struct, no `return`
  inside a loop in a function an entry point reaches, and at most 13 storage buffers a stage.
- Frame budget: whole app frames at 3840x2160 on the 5080, which is about 1.5 times the 5090's milliseconds. 16.7
  ms is the floor and about 8 ms the goal. Measure on the 5090 through labd, scale, and say that you scaled.
  Recorded cost and VRAM calls: `design/render-architecture-2026-10-20.md`.
- The `hosted_pace` example (`cargo run --release -p cubarium --example hosted_pace`, as a lab timing job, with
  the sim at 1x and the camera moving) reports the app's two rates (camera pictures a second, world versions a
  second) and the picture thread's CPU time. labd runs tasks at idle priority, so run its timing arms in the
  app's class (`chrt -o 0` inside the lab task) and read the per-picture `runq` wait (`CUBARIUM_FRAME_LOG=1`)
  before blaming the code for a slow tail.
- Every render pass has a footprint rule: once a world cell is smaller than a pixel, one sample a pixel.
- To save per-pixel memory, cut first what leaves the look alone. Thinner anti-aliasing is Wrysk's option.

## Git

- Commit by path, then look at what went in: `git commit -m "..." -- <file> <file>`, `git show --stat HEAD`.
- A file that holds other sessions' uncommitted text: change it with the Edit tool (a script that opens it for
  writing can leave it empty), then commit only your lines through a temporary index:
  `GIT_INDEX_FILE=<tmp> git read-tree HEAD`, `git update-index --cacheinfo`, `git write-tree`, `git commit-tree`,
  `git update-ref refs/heads/main NEW OLD`, then set the same blob in the real index.
- Move a ref only with `git update-ref <ref> NEW OLD`, which fails if someone else moved it first.
- If a working file's uncommitted text is lost, copy Lore's database (`~/.local/share/lore/lore.db`) aside at
  once, before it reindexes, and rebuild the text from its chunks table (open the copy read-only).
- Font files stay out of git. Commit the manifests with each font's download URL; `scripts/fetch-ui-fonts.sh`
  fetches the Godot fonts into `game/fonts/` (ignored; the `.import` files are committed).
- Codex commits carry only `Co-Authored-By: Codex (<the model the job ran>) <noreply@openai.com>`, and Gemini's
  `Co-Authored-By: Gemini Neon (Antigravity) <noreply@google.com>`, with no `Claude-Session:` line. Check
  `git log main..<branch>` before merging a worker's branch.

## Tools

- graft: `graft skeleton <file>` for a file's API, `graft grep "<literal>"` for every occurrence,
  `graft callers <symbol>` before changing a symbol. It refreshes its own index.
- Lore: `bundle` answers what was decided and why, and how a system is set up, with quoted sources. Its header
  lists `NO MATCH FOR:` terms it did not answer. It is often switched off to free VRAM.
- Parameters: `cargo run -p cubarium-voxel-sim --example params -- --write design/parameters.md` regenerates the
  parameter table and `crates/cubarium-voxel-sim/params/defaults.txt`. Run it through the build slot with
  `SLOT_GPU=none SLOT_REMOTE=0`, so that it takes no card and writes into your own tree.
- Interface: the spec is `design/ui/design-language.md`, and mock-ups are local HTML pages under
  `design/ui/round*/`. The Godot theme is in `game/ui/neon/`, built for editing in the Godot editor (resources
  in the Inspector, scenes in `.tscn`). Pixel fonts need integer sizes with antialiasing off. The Gridlite font
  file is a trial, so its placeholder boxes are expected.
- A sim profile's phase timers overlap: read the timeline spots and compare with a one-thread run.
