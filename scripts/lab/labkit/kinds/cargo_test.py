"""cargo-test: a test suite at one exact commit, in a build slot (or a snapshot tree on a remote
host), with its exit status. The suite runs in the slot, so it holds the slot's lease to the end.

    kind = "cargo-test"
    repo = "."
    commit = "working"     # or a ref / sha
    command = ["cargo", "nextest", "run", "--workspace", "--exclude", "cubarium-gpu"]
    profile = "debug"      # which target/<profile> to seed by reflink
    gpu = true             # the suite uses the GPU (one GPU task at a time per GPU; labkit/hosts.py)
    artifacts = { "libcubarium_godot.so" = "release/libcubarium_godot.so" }
                           # optional: files under the target dir copied to {out}/artifact/NAME, with
                           # meta.json (commit, sha256) beside them; a remote host's come home with
                           # the outputs (scripts/app-ext-remote.py builds the app extension so)

No `hosts` needed: the suite runs only where labd's rust at the desktop's version is (a remote host
after `lab bootstrap HOST`), a `cargo nextest` command only where nextest is too (hosts.toml `tools`
or the probe), a GPU suite on the 5090, and a remote host builds from the commit's source archive
(kinds/build.py SOURCE_EXCLUDES; everything tracked under assets/ ships, so `-p cubarium --lib` and the
render check's device tests read the same art pack, models and voxel textures there). On a
remote host the daemon runs the command under labkit/toolchain.py env_script with labd's homes under
the host's root and the desktop's version at launch, never the host's own rustc.

Resuming (LAB-UNBLOCK, 2026-12-06): a nextest run a VRAM watchdog stopped is revived by `lab revive JOB`
(labkit/daemon.py) with only the tests that did not pass: `resume_skip` reads the PASS lines of the task's
log (every attempt is appended there) and gives snaprun `--resume-skip`, which leaves them out through a
nextest profile (labkit/snaprun.py, resume_command). It works on any lane and host: the names travel in
the argv, the profile file is written beside the outputs where the run is.
"""

from pathlib import Path

from ..core import Kind, SpecError, Task
from ..snaprun import encode_skip, passed_tests
from .build import pin, seeds, source_key, workspace_args


class CargoTest(Kind):
    name = "cargo-test"
    description = "cargo test/nextest suite at a commit (snapshot tree), detached"

    def validate(self, spec, ctx):
        pin(spec, ctx)
        spec.setdefault("command", ["cargo", "nextest", "run", "--workspace", "--exclude", "cubarium-gpu"])
        if not isinstance(spec["command"], list) or spec["command"][:1] != ["cargo"]:
            raise SpecError("command must be a cargo argv list")
        spec.setdefault("profile", "debug")
        artifacts = spec.setdefault("artifacts", {})
        if not isinstance(artifacts, dict) or not all(
                isinstance(k, str) and isinstance(v, str) and k and "/" not in k and k not in (".", "..")
                and v and not v.startswith("/") and ".." not in v.split("/") for k, v in artifacts.items()):
            raise SpecError("artifacts must map a file name to a path relative to the target dir")
        spec.setdefault("threads", ctx.inventory.build.get("threads", 16) if ctx.inventory else 16)
        spec.setdefault("mem_gb", ctx.inventory.build.get("mem_gb", 16) if ctx.inventory else 16)
        return spec

    def plan(self, job, ctx):
        spec = job.spec
        workspace, meta = workspace_args(ctx, spec["commit"])
        collect = [a for name, rel in sorted(spec.get("artifacts", {}).items()) for a in ("--artifact", f"{name}={rel}")]
        argv = [ctx.python, str(ctx.lab_dir / "snaprun.py"), "--repo", spec["repo"], "--commit", spec["commit"],
                *workspace, *[a for s in seeds(ctx, spec["repo"]) for a in ("--seed", s)],
                "--profile", spec["profile"], *collect, "--out", "{out}", "--", *spec["command"]]
        source = source_key(ctx, spec["repo"], spec["commit"])
        # Left unwrapped: the daemon wraps it at launch with the desktop's version then, so a task queued
        # across a desktop rust upgrade still runs (and places) at the desktop's current version.
        remote = ["{python}", "{lab}/snaprun.py", "--commit", spec["commit"], "--trees", "{lab}/../trees",
                  "--source-tar", "{input:" + source + "}", "--profile", spec["profile"], "--out", "{out}",
                  "--target-dir", "{lab}/../target", *collect,
                  "--", *spec["command"]]
        return [Task(name="test", argv=argv, remote_argv=remote, inputs=[source],
                     hosts=spec.get("hosts"), needs=list(spec.get("needs", [])), arch=ctx.arch, threads=spec["threads"], mem_gb=spec["mem_gb"],
                     est_h=spec.get("est_h", 0.25), timeout_h=spec.get("timeout_h", 1), gpu=spec.get("gpu", False), vram_gb=spec.get("vram_gb"),
                     gpu_share=spec.get("gpu_share", False), gpu_fallback=spec.get("gpu_fallback", True),
                     env={"CARGO_BUILD_JOBS": str(spec["threads"])},
                     meta=dict(meta, kind="cargo-test"))]

    def finish(self, job, ctx):
        view = job.tasks.get("test")
        if view is None:
            return "no test task"
        tail = ""
        try:
            tail = "\n".join((view.out / "stderr.log").read_text(errors="replace").splitlines()[-15:])
        except OSError:
            pass
        verdict = "passed" if view.state == "done" else f"FAILED ({view.state}, exit {view.rc})"
        dirty = " (dirty snapshot)" if job.spec.get("dirty") else ""
        return f"tests {verdict} at {job.spec['commit'][:12]}{dirty}\n{tail}"


def with_skip(argv, blob):
    """A snaprun argv with `--resume-skip blob` before its command's `--`."""
    if not argv or "--" not in argv:
        return argv
    at = argv.index("--")
    return [*argv[:at], "--resume-skip", blob, *argv[at:]]


def resume_skip(task, out):
    """Set a cargo-test task's argv (and remote argv) to leave out the tests its log at `out`
    (stderr.log, every attempt) shows passed. Returns how many are left out (0: nothing to skip or not
    a nextest run of this kind; the task then runs whole). The first argv is kept in meta.resume_base,
    so a second revive counts from the whole log again."""
    if task.meta.get("kind") != "cargo-test":
        return 0
    base = task.meta.get("resume_base") or dict(argv=list(task.argv),
                                                 remote_argv=list(task.remote_argv) if task.remote_argv else None)
    command = base["argv"][base["argv"].index("--") + 1:] if "--" in base["argv"] else []
    if command[:3] != ["cargo", "nextest", "run"]:
        return 0
    try:
        text = (Path(out) / "stderr.log").read_text(errors="replace")
    except OSError:
        return 0
    passed = passed_tests(text)
    if not passed:
        return 0
    blob = encode_skip(passed)
    task.argv = with_skip(base["argv"], blob)
    if base["remote_argv"]:
        task.remote_argv = with_skip(base["remote_argv"], blob)
    task.meta = dict(task.meta, resume_base=base)
    return sum(len(names) for names in passed.values())
