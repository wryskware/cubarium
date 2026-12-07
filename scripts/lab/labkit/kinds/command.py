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

Any card, any host (LAB-ANY-GPU, Wrysk 2026-12-06: "make the capture jobs able to run on the remote
cards too!!! stop depending on local files! we can copy them!"): a job that names its checkout with
`tree` runs unchanged on the desktop or on another host's card.

    tree = "/build/cubarium-worktrees/clouds"   # the checkout it runs in; its commit (uncommitted
                         # edits to tracked files snapshotted at submit) is what runs elsewhere
    argv = ["bash", "/build/scratch/CLOUDS/capture.sh"]
    outputs = "/build/scratch/CLOUDS"           # where it writes; a run elsewhere comes home here
    files = ["/build/scratch/HORIZON/world5"]   # what it reads outside the tree (saves, configs)
    tree_files = [...]   # ignored or archive-excluded files the tree needs (default: the voxel
                         # textures and the fine models, PORTABLE_TREE_FILES)
    home = ["bash", "/build/scratch/CLOUDS/sheet.sh"]   # optional: CPU-only, on the desktop, after
                         # the run's outputs are home (sheets, films: tools every host need not have)
    gpu = true           vram_gb = 6

On the desktop it runs in `tree` as written. Elsewhere labd ships the commit's source archive (the
cargo-test kind's), unpacks it under the host's labd root with its shared target (labkit/snaprun.py
--link-target), stages `files`, `tree_files` and the scripts in `outputs`, and labkit/portrun.py
rewrites each literal local path (tree, outputs, staged files) in those scripts to its copy there; the
outputs are mirrored home into `outputs`. A literal /build or /home path the job's scripts name that
none of these cover keeps it on the desktop (`lab submit` says which). Both get LAB_TREE, LAB_OUT,
LAB_COMMIT and LAB_FILES (each file of the list form of `files` as $LAB_FILES/NAME, here and there). A
script that runs Godot needs a host with Godot (needs "godot": the desktop's PATH, the remote probe).
Template: scripts/lab/templates/capture-job.toml.

Placeholders: {out} task outputs, {job} job dir, {bin} the requested binary,
{input:KEY} any artifact, {python}, {lab}. Display variables are scrubbed for every
task; a window needs hidden = true (scripts/hidden.sh, local host only).
"""

import math
from pathlib import Path
import re

from ..core import GPU_DEVICES, Kind, SpecError, Task, basic_lane, basic_lane_refusal, gpu_lane, needs_pin
from .build import source_key
from .staging import file_inputs

FIELDS = ("threads", "mem_gb", "l3", "instances", "arch", "hosts", "local_only", "done_marker", "fail_marker", "cwd", "env", "stdout",
          "stderr", "hidden", "liveness", "timeout_h", "est_h", "retries", "resume_argv", "produces",
          "rlimit_as_gb", "inputs", "quick", "fetch_checkpoints", "gpu", "gpu_share", "vram_gb", "files",
          "needs", "gpu_fallback", "outputs")
WINDOWED = ("window",)
# What a capture needs in its tree that the source archive (kinds/build.py SOURCE_EXCLUDES) or git
# leaves out: the voxel textures (crates/cubarium/src/voxel/mod.rs textures_dir) and the fine models in
# the main checkout's ignored art/gen/runs (crates/cubarium-voxel/src/registry.rs models_dir and the
# rigs' dir, crates/cubarium/src/voxel/buildings.rs). [lab] tree_files overrides; a job's own too.
PORTABLE_TREE_FILES = ("assets/voxel-textures", "art/gen/runs/fine-voxel-2026-10-23/models",
                       "art/gen/runs/frondgrazer-rig-2026-10-24/rig", "art/gen/runs/shredder-rig-2026-11-27/rig",
                       "art/gen/runs/building-models/models")
SCRIPT_SUFFIXES = (".sh", ".bash", ".py", ".toml")
LOCAL_PATH = re.compile(r"(?<![\w.~-])(/(?:build|home)/[^\s'\"`;|&<>()$,\]]+)")
SYSTEM_ROOTS = ("/usr", "/bin", "/etc", "/dev", "/proc", "/opt", "/lib")
# Godot run as a command: `godot ...`, `godot4 ...`, `"$godot_bin" ...` / `$GODOT_BIN ...`.
GODOT_RUN = re.compile(r"(?:^|[\s;&|(`])(?:godot4?|\"?\$\{?(?:godot_bin|GODOT_BIN)\}?\"?)\s+-", re.MULTILINE)
FILES_DIR = "{job}/inputs/files"   # where the list form of `files` stages each file: $LAB_FILES/NAME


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
        files = {source: FILES_DIR + "/" + Path(str(source)).name for source in listed}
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


def under(path, root):
    try:
        return Path(path).resolve().is_relative_to(Path(root).resolve())
    except OSError:
        return False


def portable(spec, ctx):
    """A `tree` job (module docstring): pin its commit, stage what it reads, and work out what its
    scripts need. Sets spec["portable"] (the plan's record) and spec["portable_notes"] (lab submit)."""
    tree = ctx.path(spec, spec["tree"])
    if not (tree / ".git").exists():
        raise SpecError(f"tree: {tree} is not a git checkout")
    pinned = ctx.resolve_commit(tree, spec.get("commit") if spec.get("commit") not in (None, "working") else None)
    outputs = spec.get("outputs")
    if not isinstance(outputs, str) or not outputs:
        raise SpecError("a tree job names where it writes: outputs = \"/build/scratch/LABEL\"")
    outputs = ctx.path(spec, outputs)
    if under(outputs, tree):
        raise SpecError("outputs must lie outside the tree (the tree is rebuilt from the commit elsewhere)")
    notes = []
    # A spec naming its commit runs that commit, not the tree's working state: the note is for the latter.
    untracked = [] if spec.get("commit") not in (None, "working") else [
        line[3:] for line in subprocess_lines(["git", "-C", str(tree), "status", "--porcelain",
                                               "--untracked-files=normal"]) if line.startswith("?? ")]
    if untracked:
        notes.append("untracked files are not in the commit a run elsewhere builds (add or commit them): "
                     + ", ".join(untracked[:5]) + (" ..." if len(untracked) > 5 else ""))
    listed = spec.get("tree_files")
    if listed is None:
        listed = list(ctx.inventory.get("tree_files", PORTABLE_TREE_FILES) if ctx.inventory else PORTABLE_TREE_FILES)
    if not isinstance(listed, list) or not all(isinstance(r, str) and r and not r.startswith("/")
                                               and ".." not in Path(r).parts for r in listed):
        raise SpecError("tree_files must be a list of paths relative to the tree")
    files = dict(spec.get("files") or {})
    links = {}
    for rel in listed:
        local = tree / rel
        if not local.exists():
            continue   # a tree without it (an older commit) runs without it here too
        destination = "{job}/inputs/tree/" + rel
        files[str(local.resolve())] = destination
        links[rel] = destination
    spec["files"] = files
    # The home step runs on the desktop as written: its scripts are neither rewritten nor a reason to stay.
    home = {str(Path(t)) for t in spec.get("home") or () if Path(t).is_absolute()}
    # The run's scripts: those its argv names, then (three levels) the scripts in the outputs folder
    # or among `files` that an included script names by path. Other files lying in the folder
    # (an older job's scripts) are not the job's.
    scripts = [str(Path(t)) for t in spec["argv"]
               if Path(t).is_absolute() and Path(t).suffix in SCRIPT_SUFFIXES and Path(t).is_file()]
    nearby = [p for p in sorted(outputs.iterdir()) if p.is_file() and p.suffix in SCRIPT_SUFFIXES] \
        if outputs.is_dir() else []
    nearby += [Path(f) for f in files if Path(f).suffix in SCRIPT_SUFFIXES and Path(f).is_file()]
    for _ in range(3):
        texts = ""
        for script in scripts:
            try:
                texts += Path(script).read_text(errors="replace")
            except OSError:
                pass
        # named as a path ("$S/make_sheet.py", a full path), not a word in a comment
        more = [str(p) for p in nearby if str(p) not in scripts and re.search(rf"/{re.escape(p.name)}\b", texts)]
        if not more:
            break
        scripts += more
    scripts = [script for script in dict.fromkeys(scripts) if script not in home]
    covered = [str(tree), str(outputs), *files]
    stray, text = [], ""
    for script in scripts:
        try:
            body = Path(script).read_text(errors="replace")
        except OSError:
            continue
        text += body + "\n"
        for found in LOCAL_PATH.findall(body):
            found = found.rstrip(".:")
            if not any(found == c or found.startswith(c.rstrip("/") + "/") for c in covered) \
                    and not found.startswith(SYSTEM_ROOTS):
                stray.append(found)
    stray = list(dict.fromkeys(stray))
    if stray:
        notes.append("kept on this machine: its scripts name local paths it does not stage (add them to "
                     "files, or write under outputs): " + ", ".join(stray[:6]))
    needs = list(spec.get("needs") or [])
    if re.search(r"\bcargo\b", text + " ".join(spec["argv"])) and "rust" not in needs:
        needs.append("rust")
    if re.search(r"\bnextest\b", text + " ".join(spec["argv"])) and "nextest" not in needs:
        needs.append("nextest")
    if needs:
        spec["needs"] = needs
    # A script that runs Godot (the merge checks' Godot job) goes only to hosts that have it. Recorded
    # here and made a need when labd plans the task (plan_portable), so a daemon that does not yet probe
    # hosts for Godot never sees a need it cannot place.
    godot = bool(GODOT_RUN.search(text + "\n" + " ".join(spec["argv"])))
    spec["portable"] = dict(tree=str(tree), commit=pinned["commit"], dirty=pinned["dirty"], outputs=str(outputs),
                            links=links, scripts=scripts, stray=stray, godot=godot)
    spec["portable_notes"] = notes
    spec["cwd"] = str(tree)
    spec["outputs"] = str(outputs)


def subprocess_lines(argv):
    import subprocess
    try:
        done = subprocess.run(argv, capture_output=True, text=True, timeout=20)
    except (OSError, subprocess.TimeoutExpired):
        return []
    return done.stdout.splitlines() if done.returncode == 0 else []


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
    if task.meta.get("local_inputs") or task.meta.get("portable"):
        return   # a tree job's literal tree and outputs are staged elsewhere (portable)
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
        if "home" in spec:
            home = spec["home"]
            if not isinstance(home, list) or not home or not all(isinstance(a, str) for a in home):
                raise SpecError("home must be a nonempty list of strings")
        if spec.get("tree") and not spec.get("portable"):
            if "timing" in spec or spec.get("binary") or spec.get("hidden"):
                raise SpecError("a tree job has no timing, binary or hidden window (those stay as before)")
            listed = spec.get("files")
            if isinstance(listed, list):
                stage_files(spec, ctx)   # the list form, normalized before the tree's own are added
            portable(spec, ctx)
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
        port = spec.get("portable")
        if port:
            return self.plan_portable(job, ctx, spec, fields, argv)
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

    def plan_portable(self, job, ctx, spec, fields, argv):
        """A tree job (module docstring): the run, placed anywhere its needs allow, and its home step."""
        port = spec["portable"]
        fields.pop("outputs", None)
        commit = port["commit"]
        source = source_key(ctx, port["tree"], commit)
        # LAB_FILES: the folder holding each file the list form of `files` names, as NAME (on the desktop
        # labd links them there; elsewhere they are staged there), so a script reads "$LAB_FILES/world5"
        # instead of naming a desktop path.
        env = dict(fields.pop("env", {}) or {}, LAB_COMMIT=commit, LAB_TREE=port["tree"], LAB_OUT="{out}",
                   LAB_FILES=FILES_DIR)
        meta = dict(fields.pop("meta", {}) or {}, portable=port)
        if port.get("godot"):
            fields["needs"] = sorted(set(fields.get("needs") or ()) | {"godot"})
        if port["stray"]:
            meta["local_inputs"] = True   # its scripts name local paths nothing stages
        name = spec.get("task", "run")
        paths = "{job}/.portable/" + name + ".json"
        # Elsewhere: the commit's tree under the host's labd root, its target the host's shared one
        # (linked as tree/target, so a script's target/release/... path works), then portrun.py puts
        # the staged files in place and rewrites the scripts' local paths before the command runs.
        remote = ["{python}", "{lab}/snaprun.py", "--commit", commit, "--trees", "{lab}/../trees",
                  "--source-tar", "{input:" + source + "}", "--profile", "release", "--out", "{out}",
                  "--target-dir", "{lab}/../target", "--link-target",
                  "--", "{python}", "{lab}/portrun.py", "--paths", paths, "--", *argv]
        home_argv = spec.get("home")
        run_fields = dict(fields)
        if home_argv:
            run_fields.pop("done_marker", None)   # the home step finishes the job: its markers
        run = Task(name=name, argv=argv, remote_argv=remote, outputs=port["outputs"], env=env,
                   inputs=list(fields.pop("inputs", []) or []) + [source],
                   meta=meta, **{k: v for k, v in run_fields.items() if k not in ("inputs",)})
        if not home_argv:
            return [run]
        home = Task(name=name + "-home", argv=list(home_argv), deps=[name], local_only=True, gpu=False,
                    threads=1, mem_gb=2, cwd=port["outputs"], outputs=port["outputs"],
                    env=dict(env, LAB_OUT=port["outputs"]), est_h=0.2, timeout_h=1,
                    stdout="{out}/home-stdout.log", stderr="{out}/home-stderr.log",
                    done_marker=spec.get("done_marker"), fail_marker=spec.get("fail_marker"),
                    meta=dict(kind="command", home_for=name))
        return [run, home]

    def finish(self, job, ctx):
        if job.spec.get("portable") and job.spec.get("home"):
            view = job.tasks.get(job.spec.get("task", "run") + "-home")
            if view is not None:
                return f"{view.name} {view.state} rc={view.rc} on {view.host}; outputs {view.out}"
        name = job.spec.get("task", "run") + ("-timing" if "timing" in job.spec else "")
        view = (job.tasks.get(name) if "prebuild" in job.spec or "timing" in job.spec
                else next(iter(job.tasks.values()), None))
        if view is None:
            return "no task"
        return f"{view.name} {view.state} rc={view.rc} on {view.host}; outputs {view.out}"
