# Merge checks

After a merge to main, one command submits every check for the merged commit to labd:

    scripts/merge-checks/submit.py <sha>

It prints each job's name and id and returns at once; wait on the ids with `lab wait` (one
waiter for the batch). `--dry-run` writes the specs without submitting; `--only suite,ws`
submits a subset; `--render yes|no` forces the GPU jobs on or off; `--base REF` compares with
another commit than `<sha>^1` when deciding them. Specs and the Godot job's outputs land in
`runs/merge-checks/<label>/` of the main checkout (label `mc-<sha8>`, or `--name`).

The GPU jobs ask labd for any card (`--gpu auto`, the default; LAB-ANY-GPU 2026-12-06): labd gives each
the first card that can run it when it starts (`scripts/lab/README.md` "Any card"). The Godot job is a labd
tree job (LAB-PORTABLE 2026-12-07): on the desktop it runs in the `--godot-tree` worktree as before, on
any other host with a card and Godot in labd's unpacked tree of the commit, with the fonts and fine models
linked in and its outputs mirrored home. `lab submit` refuses a job that only one host could run
and names why (`scripts/lab/README.md`, One host only); a named `--gpu` card says `confine = "allow"` with a
`why`. Each job's line shows its id and where and when labd says it starts. The card that looks open at submit is printed for
information. `--gpu 5090|5080|3080ti|3070` names a card, which is kept. A render job a VRAM watchdog stopped resumes with `lab revive <id>`: only
the tests that had not passed run again, on whichever card is open.

| job | what it covers | where it runs | expected |
|---|---|---|---|
| `-suite` | every workspace crate's lib, bin and integration tests (`--workspace`, so a new crate is in without an edit) except `cubarium-gpu`, `cubarium-water-gpu` and `cubarium-godot`, and except the device-opening tests (the `gpu` group's filter in `.config/nextest.toml`, negated) | CPU; eidolon first, then vesper or wardian, the desktop last (labd places it) | ~10-20 min |
| `-ws` | `cargo check --workspace --all-targets` (examples, benches and tests type-check) | CPU; either host | ~5 min |
| `-rtx` | `cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets` | CPU; either host | ~5 min |
| `-release` | `cargo check --workspace --release --lib --bins --examples`: type-checks with `debug_assertions` off, so a `#[cfg(debug_assertions)]` item that release code still names (inside `debug_assert!`) fails, as do release-only warnings | CPU; either host | ~10 min cold |
| `-godot` | the app's extension built at the commit (the desktop's dedicated worktree, or labd's tree of the commit elsewhere), then `game/tests/shell_test.gd`, `game/tests/quit_test.gd --at running`, and `cargo nextest run -p cubarium-godot --lib` against the same debug build (`godot-shell.sh`) | any card on a host with Godot, shared (4 GB VRAM, 10 GB) | ~15-25 min |
| `-render-KofN` | the `gpu` group of `cubarium-gpu` and `cubarium` (renderer and app device tests), pinned to the commit, under nextest's `render` profile (several at once, see Device tests), split into N jobs by `nextest --partition hash:K/N` (`--render-shards N`, default 4; 1 gives one `-render` job) | any card each, shared (3 at once and 3.3 GB VRAM for any card; a named card as many as its memory takes, up to 8; 10 GB); only when a renderer path changed | warm: ~10 card minutes for all shards together (RENDER-FAST: a uniform sample of 60 tests took 11 s of the 5090 three at once, extrapolated to ~6-8 min there; slower hosts more); cold driver caches (a shader edit, a host new to a shard's tests) ~58 card minutes (RENDER-PAR, measured). `submit.py` prints both before it submits. Before RENDER-PAR: 33-51 min a shard on the laptop cards, ~85 min for the whole suite on the 5090 |
| `-water` | all of `cubarium-water-gpu`, its device tests switched on (`CUBARIUM_WATER_GPU_TESTS=1`) | any card, shared (4 GB VRAM, 6 GB); only when a water path changed | ~5-10 min |

The renderer paths are the app and renderer crates, `cubarium-session`, `cubarium-water-gpu`,
`cubarium-voxel` (the world they draw from), `.config/nextest.toml` and the Cargo files; the
water paths are `cubarium-water-gpu`, `cubarium-voxel`, `cubarium-rules` and the same config
files (`RENDER_PATHS`, `WATER_PATHS` in `submit.py`).

## Why release is a check and not a build

`cargo check --release` runs the whole type check with release's cfg (no `debug_assertions`),
which is where the release-only breakage has come from (2026-11-29: a test-or-debug method
called in a `debug_assert!`, which release still type-checks). A release build adds code
generation and linking, which this workspace does not break on its own, at many times the cost.

## Device tests

A test that opens a device belongs to the `gpu` group in `.config/nextest.toml` (by where it
lives: the device crates, `sink::gpu::`, or a cubarium test module named `gpu_*`). The CPU
suite runs everything outside it; the render shards run it on whatever cards labd gives them. A device test put
elsewhere would open a device from the CPU suite: give its module a `gpu_` name.

In a plain `cargo nextest run` the group runs one at a time. The render jobs pass `--profile render`,
which takes the tests out of the group so that `NEXTEST_TEST_THREADS` (set by `submit.py`'s
`render_threads` from the card's memory: 1.1 GB a test at its peak beside labd's 3 GB reserve) says how
many run at once.

What a device test costs is building the renderer's pipelines (RENDER-PAR, 2026-12-07). Two things
made that slow and are fixed: wgpu's shader debug info, which every debug build had on and which made
the SPIR-V writer count newlines for every statement (devices now open without it; `WGPU_DEBUG=1`
brings it back for a debugger), and the drivers' shader caches, about 1 GB shared with the app and
full, so every run compiled cold. A nextest setup script (`scripts/nextest/gpu-shader-cache.sh`) now
gives the tests one cache of their own on each machine, `~/.cache/cubarium-test-shaders` (8 GB cap).
NVIDIA's cache is kept per card and per test binary name, and tests running side by side each write a
sibling file, so the first runs after a shader edit or on a new machine are still partly cold.

What a warm device test costs (RENDER-FAST, 2026-12-07, measured): the tests that took 50-140 s in
RENDER-PAR's "warm" pass take 1-4.5 s alone on a warm 5090. Their long times were cold compiles: a hash
shard landing on a host that had never run its tests, a sibling cache that had not seen them (8 siblings
after 8-at-once runs, each holding a different subset), or another card. Warm, a core test builds about
380 pipelines, and the time is our CPU per pipeline: naga 45 % (WGSL parsing alone 20 %), the driver's
cache lookups 20 %, malloc 15-20 %. So the next large cut is fewer pipelines per test (a test that uses
one pass still builds the whole render core), not caching.

The setup script also sets `CUBARIUM_PIPELINE_CACHE` to `~/.cache/cubarium-test-shaders/wgpu`: the
renderer's own wgpu pipeline cache, one file per adapter and driver, which every test process seeds from
(read-only, so no sibling lottery) and saves to when it grew. The integration tests used to share the
app's file instead. Saves cannot be merged (wgpu has no vkMergePipelineCaches): a save leaves a newer file
that holds at least as much, so pipelines from tests that ran side by side can be lost until a later test
saves them again.

## Not covered

- The GDScript tests other than `shell_test` and `quit_test` (`game/tests/*.gd`): run by hand.
- `cubarium-water-gpu`'s CPU-only tests run only in the `-water` job, so only when a water path
  changed.
- Release *builds* and links (see above), the Windows cross build, and EC2/aarch64 builds.
- Studies, benches and timing: none of these is a timing check.
