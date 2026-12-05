"""command: any headless argv with resources (the escape hatch).

    kind = "command"
    argv = ["target/release/examples/voxel_census", "1", "seed=3", "run={out}/run"]
    threads = 1          mem_gb = 2         l3 = true       est_h = 1.5
    instances = 1        # independent processes splitting threads; with l3 each gets one group
                         # (they may differ); LABD_INSTANCE_CPUS lists each one's CPUs, `;`-separated
    # hosts: leave it out. labd places by needs (local files, nextest, GPU, memory, threads); a
    #   name is a rare explicit pin, and ["ec2"] opts in to paid hosts. needs = ["nextest"] names a
    #   tool argv doesn't show; same_host = true keeps a CPU comparison's tasks on one host and L3 class.
    binary = { commit = "HEAD", name = "voxel_census" }   # optional: {bin} in argv
    liveness = { stall_min = 30, paths = ["run/status"] }
    done_marker = "run/DONE"     fail_marker = "run/FAILED"    hidden = false    timeout_h = 3
    quick = true         # quick lane (`lab quick -- argv...` writes this spec for you)
    gpu = true           # needs the GPU: one GPU task per GPU; a small one passes CPU-only reservations
    prebuild = ["cargo", "build", "-p", "cubarium-godot"]  # optional CPU-only phase before GPU admission
    files = { "configs/x.toml" = "{job}/inputs/x.toml" }   # or a list of paths ({job}/inputs/files/NAME)
                         # local files/dirs staged to a remote host, as the batch kind stages its
                         # inputs; argv names the local path and runs with the staged copy there (a
                         # .toml's relative include/path references come along). Local hosts use
                         # the files in place.

Placeholders: {out} task outputs, {job} job dir, {bin} the requested binary,
{input:KEY} any artifact, {python}, {lab}. Display variables are scrubbed for every
task; a window needs hidden = true (scripts/hidden.sh, local host only).
"""

import math
from pathlib import Path
import re

from ..core import GPU_DEVICES, Kind, SpecError, Task, basic_lane, basic_lane_refusal, gpu_lane, needs_pin
from .staging import file_inputs

FIELDS = ("threads", "mem_gb", "l3", "instances", "arch", "hosts", "local_only", "done_marker", "fail_marker", "cwd", "env", "stdout",
          "stderr", "hidden", "liveness", "timeout_h", "est_h", "retries", "resume_argv", "produces",
          "rlimit_as_gb", "inputs", "quick", "fetch_checkpoints", "gpu", "gpu_share", "vram_gb", "files",
          "needs", "gpu_fallback")
WINDOWED = ("window",)


def headless_check(argv, hidden):
    for flag, value in zip(argv, argv[1:]):
        if flag in ("--gpu-target", "--sink-target") and value in WINDOWED and not hidden:
            raise SpecError("a windowed target needs hidden = true (scripts/hidden.sh); tasks are headless")


def stage_files(spec, ctx):
    """Normalize `files` to {resolved local path: destination under {job}/}, the batch kind's form
    (staging.file_inputs), and point argv tokens naming a source (as written, or key=value /
    --flag=value) at the resolved path, which the daemon swaps for the staged copy on a remote host."""
    files = spec.get("files")
    if files is None:
        return
    if isinstance(files, list):
        listed = files
        files = {source: "{job}/inputs/files/" + Path(str(source)).name for source in listed}
        names = [Path(str(source)).name for source in listed]
        if len(set(names)) != len(names):
            raise SpecError("files: two listed files share a name and would stage to one copy; "
                            "use the table form {local path = destination} to give each its own destination")
    if not isinstance(files, dict) or not all(isinstance(k, str) and isinstance(v, str) for k, v in files.items()):
        raise SpecError("files must be a table {local path = destination} or a list of local paths")
    resolved, aliases = {}, {}
    for source, destination in files.items():
        if not destination.startswith("{job}/") or ".." in Path(destination).parts:
            raise SpecError(f"files: destination {destination!r} must be under {{job}}/ (e.g. {{job}}/inputs/NAME)")
        path = ctx.path(spec, source)
        if not path.exists():
            raise SpecError(f"files: {source} does not exist")
        file_inputs(path, destination, resolved)
        real = str(path.resolve())
        for alias in (source, str(path)):
            if alias != real:
                aliases[alias] = real
    spec["files"] = resolved

    def point(token):
        if token in aliases:
            return aliases[token]
        head, sep, value = token.partition("=")
        return head + sep + aliases[value] if sep and value in aliases else token

    for key in ("argv", "prebuild", "timing"):
        if key in spec:
            spec[key] = [point(a) for a in spec[key]]


CODE_SPLIT = re.compile(r"[\s'\"`;&|()<>,]+")
SHELLS = ("bash", "sh", "fish", "zsh", "python", "python3")


def code_strings(argv):
    """The code of `bash -c CODE` / `python3 -c CODE` style arguments."""
    return [code for flag, code in zip(argv, argv[1:])
            if flag == "-c" and argv and Path(argv[0]).name.startswith(SHELLS)]


def local_paths(argv, cwd, files):
    """argv tokens (or the value of key=value / --flag=value) naming an existing local file:
    relative to the task's local cwd, or absolute under $HOME (a worktree binary, local data).
    Words inside `-c` code count too. Placeholders and staged `files` are portable, and system
    paths exist on every host."""
    home = Path.home()
    found = []
    words = list(argv) + [w for code in code_strings(argv) for w in CODE_SPLIT.split(code)]
    for arg in words:
        for token in {arg, arg.partition("=")[2]}:
            if not token or "{" in token or token in files or token.startswith("-"):
                continue
            path = Path(token)
            if not path.is_absolute():
                if not cwd:
                    continue
                path = Path(cwd) / path
            elif not path.is_relative_to(home):
                continue
            try:
                if path.exists():
                    found.append(token)
            except OSError:
                continue
    return found


def runs_cargo(argv):
    """A cargo command needs the source tree it runs in."""
    if not argv:
        return False
    return Path(argv[0]).name == "cargo" or any("cargo" in CODE_SPLIT.split(code) for code in code_strings(argv))


def refresh_local_inputs(task, repo):
    """Mark a planned command task's local need with today's rules (`lab unpin` widens tasks planned
    before them). Only ever adds the mark."""
    if task.meta.get("local_inputs"):
        return
    literal = task.cwd and "{" not in task.cwd and task.cwd != str(repo)
    if literal or local_paths(task.argv, task.cwd, task.files) or ("{" not in (task.cwd or "{") and runs_cargo(task.argv)):
        task.meta = dict(task.meta, local_inputs=True)


class Command(Kind):
    name = "command"
    description = "any headless argv with resources"

    def validate(self, spec, ctx):
        argv = ctx.require(spec, "argv", list)
        if not argv or not all(isinstance(a, str) for a in argv):
            raise SpecError("argv must be a nonempty list of strings")
        if any(k in spec.get("env", {}) for k in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET")):
            raise SpecError("tasks may not set display variables")
        headless_check(argv, spec.get("hidden", False))
        for phase in ("prebuild", "timing"):
            if phase not in spec:
                continue
            command = spec[phase]
            if not isinstance(command, list) or not command or not all(isinstance(a, str) for a in command):
                raise SpecError(f"{phase} must be a nonempty list of strings")
            if not spec.get("gpu"):
                raise SpecError(f"{phase} requires an explicit gpu lane (true or one of {', '.join(GPU_DEVICES)})")
            headless_check(command, spec.get("hidden", False))
        if "timing" in spec:
            if basic_lane(gpu_lane(spec["gpu"])):
                raise SpecError(basic_lane_refusal(gpu_lane(spec["gpu"]), "timing"))
            if gpu_lane(spec["gpu"]) != "5090":
                raise SpecError("timing requires gpu = true or 5090 (the exclusive compute lane)")
            # The work phase always shares, even if the spec omitted gpu_share.
            fields = {k: spec[k] for k in FIELDS if k in spec}
            fields["gpu_share"] = True
            Task(name="probe", argv=argv, **fields)
        if "timing_max_min" in spec:
            limit = spec["timing_max_min"]
            if "timing" not in spec:
                raise SpecError("timing_max_min requires timing")
            if isinstance(limit, bool) or not isinstance(limit, (int, float)) or not math.isfinite(limit) or limit <= 0:
                raise SpecError("timing_max_min must be a positive finite number of minutes")
        stage_files(spec, ctx)
        argv = spec["argv"]
        binary = spec.get("binary")
        if binary:
            if not isinstance(binary, dict):
                raise SpecError("binary must be a table {commit, name, tree}")
            tree = ctx.path(spec, binary.get("tree", "."))
            if needs_pin(binary):
                # commit omitted or "working": the working tree (a dirty tree is snapshotted);
                # any ref (HEAD, a sha, a branch) pins that commit.
                ref = binary.get("commit")
                pinned = ctx.resolve_commit(tree, None if ref in (None, "working") else ref)
                binary.update(tree=pinned["tree"], commit=pinned["commit"], dirty=pinned["dirty"], pinned=True)
            binary.setdefault("name", "voxel_census")
        for key in ("threads", "mem_gb", "est_h", "timeout_h"):
            if key in spec and not isinstance(spec[key], (int, float)):
                raise SpecError(f"{key} must be a number")
        Task(name="probe", argv=argv, **{k: spec[k] for k in FIELDS if k in spec})  # field validation
        return spec

    def plan(self, job, ctx):
        spec = job.spec
        fields = {k: spec[k] for k in FIELDS if k in spec}
        argv = list(spec["argv"])
        prebuild = list(spec["prebuild"]) if "prebuild" in spec else None
        timing = list(spec["timing"]) if "timing" in spec else None
        binary = spec.get("binary")
        if binary:
            key = ctx.binary(binary["tree"], binary["commit"], binary["name"], arch=binary.get("arch"),
                             package=binary.get("package"), example=binary.get("example"), bin=binary.get("bin"),
                             features=binary.get("features"), dirty=binary.get("dirty", False))
            argv = [a.replace("{bin}", "{input:" + key + "}") for a in argv]
            if prebuild is not None:
                prebuild = [a.replace("{bin}", "{input:" + key + "}") for a in prebuild]
            if timing is not None:
                timing = [a.replace("{bin}", "{input:" + key + "}") for a in timing]
            fields["inputs"] = list(fields.get("inputs", [])) + [key]
        cwd = spec.get("cwd")
        hosts = spec.get("hosts")
        local = ctx.inventory is None or hosts is None or all(
            getattr(ctx.inventory.hosts.get(h), "kind", "remote") == "local" for h in hosts)
        if cwd and "{" not in cwd:
            fields["cwd"] = str(ctx.path(spec, cwd))
        elif not cwd:
            fields["cwd"] = str(ctx.repo) if local else None   # remote default: {out}
        commands = [argv] + [c for c in (prebuild, timing) if c]
        if (cwd and "{" not in cwd) or local_paths([a for c in commands for a in c], fields.get("cwd"), fields.get("files", {})) \
                or ("{" not in (fields.get("cwd") or "{") and any(runs_cargo(c) for c in commands)):
            # A need, not a preference: these paths exist only here (labkit/hosts.py, local_need).
            fields["meta"] = dict(fields.get("meta", {}), local_inputs=True)
        if timing is not None:
            fields["gpu_share"] = True
        run = Task(name=spec.get("task", "run"), argv=argv, **fields)
        tasks = [run]
        if timing is not None:
            limit_h = spec.get("timing_max_min", 15) / 60
            timing_fields = {k: v for k, v in fields.items() if k not in (
                "gpu_share", "timeout_h", "resume_argv", "liveness", "stdout", "stderr", "meta")}
            timing_fields.update(gpu_share=False, timeout_h=min(run.timeout_h or limit_h, limit_h),
                                 est_h=min(run.est_h or limit_h, run.timeout_h or limit_h, limit_h),
                                 outputs=str(job.out / run.name), cwd=run.cwd,
                                 stdout="{job}/" + run.name + "-timing/stdout.log",
                                 stderr="{job}/" + run.name + "-timing/stderr.log",
                                 meta=dict(run.meta, timing_for=run.name))
            measure = Task(name=run.name + "-timing", argv=timing, deps=[run.name], **timing_fields)
            # The final phase checks completion and publishes artifacts from the shared output dir.
            run.done_marker, run.produces = None, {}
            run.meta = dict(run.meta, timing=measure.name)
            tasks.append(measure)
        if prebuild is None:
            return tasks
        # Ordinary persisted tasks reuse admission, cancellation, retries and reconciliation.
        # The CPU phase is an explicit CPU-only contract, like gpu=false, even for --no-run tests.
        # A compile gains nothing from one L3 group, and an L3 prebuild waits for a whole free group
        # on a busy desktop (2026-12-05: the Godot check's prebuild waited "no room in one L3 group"
        # with 16 threads free), so the CPU phase floats; the GPU phase keeps the spec's l3.
        build_fields = {k: v for k, v in fields.items() if k not in (
            "gpu", "gpu_share", "vram_gb", "done_marker", "fail_marker", "liveness", "produces",
            "resume_argv", "stdout", "stderr", "meta", "l3", "instances")}
        # A remote command defaults to its run output directory. Keep the same cwd in both
        # phases while giving the build separate output/log files (and separate rc.json).
        build_fields["cwd"] = (run.cwd or "{out}").replace("{out}", "{job}/" + run.name)
        build_fields["meta"] = dict(run.meta, prebuild_for=run.name)
        build = Task(name=run.name + "-prebuild", argv=prebuild, **build_fields)
        run.deps.append(build.name)
        run.meta = dict(run.meta, prebuild=build.name)
        return [build, *tasks]

    def finish(self, job, ctx):
        name = job.spec.get("task", "run") + ("-timing" if "timing" in job.spec else "")
        view = (job.tasks.get(name) if "prebuild" in job.spec or "timing" in job.spec
                else next(iter(job.tasks.values()), None))
        if view is None:
            return "no task"
        return f"{view.name} {view.state} rc={view.rc} on {view.host}; outputs {view.out}"
