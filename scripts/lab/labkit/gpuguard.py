"""GPU guard: labd knows every GPU job, and stops GPU work at the first GPU fault.

Why (2026-10-21): a GPU submission on the RTX 5080 could not be preempted ("device lost"), the kernel
then logged NVRM Xid 109 every few seconds for 30 minutes while labd kept starting GPU work, and the
desktop froze. None of those jobs said `gpu = true`, so the one-GPU-task-per-slot rule never applied.

Inference (`apply_spec` at submit and at ingest, `task_signals` on every planned task): a spec or task
whose argv, command, env, cached binary or a shell script it runs touches the GPU gets `gpu = true`.
Signals:
  - a cargo test run (`cargo test`, `cargo nextest run`, `cargo bench`) selecting a GPU package
    (`-p cubarium-gpu`; `[lab] gpu_packages`), the whole workspace (`--workspace`/`--all` without
    `--exclude cubarium-gpu`), nothing in a virtual workspace root that has a GPU member, or with
    `--features rtx`;
    `cargo run -p cubarium-gpu`; `cargo run --example E` whose source uses the GPU. Checks, builds and
    clippy compile only: never a signal, nor is a test run with `--no-run` (it only compiles);
  - the flags `--gpu`, `gpu=on` (true/1/yes), `--sink gpu`, `--gpu-target`, `--gpu-capture`, `--gpu-index`,
    `CUBARIUM_GPU=` and `CUBARIUM_GODOT_GPU=`;
  - `godot` (any `godot`, `godot4`, `godot.sh`, `Godot_v*` command) unless every godot command in that
    text opts out (`--import`, `--no-gpu`, `--rendering-driver dummy`, `--version`, `--help`,
    `--doctool`, `--export-*`). `--headless` alone is no opt-out: the Rust renderer still draws;
  - `nvidia-smi`; `blender` rendering (`-f`, `-a`, `--render-*`, or `bpy.ops.render.render`);
  - a binary (the command kind's `binary`, `target/*/examples/NAME`) whose example or src/bin source
    names `cubarium_gpu`, `sink::gpu` or `wgpu`, unless the argv says `gpu=off`.
  A `bash`/`sh` script argv (or a `.sh` command) has its text scanned (comments dropped, nested
  scripts too, three levels at most); `-c` code is scanned as text. Python scripts are not scanned
  (`scripts/run-study.py` is a wrapper whose text names everything). `gpu = false` on a spec opts out
  and is recorded with the signals it overrode.

Watchdog (`GpuGuard.tick`, every daemon step): the local kernel log (`journalctl -k -f -n 0`, else
`/dev/kmsg`; `[lab] gpu_watch` = auto | journal | kmsg | off, env LABD_GPU_WATCH overrides) for
`NVRM: Xid`, every up ssh host's own card's kernel journal, and every running local GPU task's stdout,
stderr and top-level `{out}/*.log` for device-loss lines. A fault is RECORDED, nothing more (Wrysk,
2026-12-06: "we need to ignore these faults. not once has any of these faults amounted to something we
care about"; the 2026-12-05 ComfyUI MMU fault held the 5090 lane for two hours with nothing of ours on
it): a `gpu-fault` event, a log line and a note in `lab status` / `lab gpu status` (kv `gpu-faults`,
the newest FAULT_NOTES). No task is stopped, delayed or refused for it; a task that itself fails fails
on its own exit code. Holds from older labd versions (kv `gpu-hold`) are cleared when labd starts, and
`lab gpu resume` stays a harmless no-op. The display 5080 has admission probes (Godot app absent,
declared VRAM plus 3 GiB free); every shared or 5080 lane has a 2 s free-VRAM watchdog that kills its
units below 1.5 GiB. A remote lane (an ssh host's own card,
core.REMOTE_GPU_LANES: wardian's 3070, vesper's 3080 Ti, eidolon's RX 5600 XT) admits shared tasks against
that host's free VRAM over ssh and only while its kernel journal is read (`remote_tick`). Both probes
follow the card's vendor (core.gpu_vendor): nvidia-smi and NVRM Xid for NVIDIA,
amdgpu's sysfs VRAM files (`amd_free_vram`) and amdgpu kernel faults (`AMDGPU_FAULT`) for AMD.

Any card (LAB-ANY-GPU 2026-12-06, `any_card`, `GpuGuard.any_card_refusal`): a `gpu = true` task takes the
5090 only while it is really free (no labd task holding its seat, not in use outside labd, a shared
task's VRAM) and otherwise the first card of FALLBACK_LANES that admits it now, local_only ones
included, with no fixed delay; the owner's own use of a card closes it (`in_use`, the notes above
IN_USE_PROBE). It shares the card it gets (LAB-IDLE 2026-12-07; Daemon.schedule sets gpu_share and the
default budget), except the 5080, one task by its own rule. scripts/lab/README.md "Any card" and "In
use outside labd". An exclusive holder whose card sits idle takes shared tasks beside it (IDLE_KEY notes).

GPU fallback for a task naming the 5090 (`GpuGuard.fallback`). Wrysk 2026-12-04: "labd needs to stop banning the 5080 because
some bs from comfyui"; asked whether labd should move GPU tests there by itself: "yes, as long as the
app is closed". LAB-UNBLOCK 2026-12-06: "we really need to stop blocking everything because the 5090 is
in use": work that needs a GPU goes to another card when the 5090 cannot take it.
A shared 5090 task the 5090 refuses for VRAM (whoever holds it: ComfyUI, our own shared peers' budgets)
starts on the first open lane of FALLBACK_LANES that admits it like any task naming that lane:
  - desktop 5080, the refusing (local) host's own display card: only while the allow marker exists
    ([lab] gpu_5080_allow_file, default /build/cubarium-tools/allow-5080, the file cargo-slot.sh
    checks: Wrysk plays on that card), the Godot app is closed, nothing else runs on that lane and it
    has the declared VRAM plus 3 GiB free. Exclusive there (`gpu_share = false`), as before;
  - vesper's 3080 Ti (16 GB), then wardian's 3070 (8 GB): an up ssh host whose lane admits it (its
    free VRAM over ssh, combined shared peaks plus 3 GiB), when the task can run there at all
    (could_ever_fit: no local files, local_only or host pin; the cargo-test kind stages the source).
    A task whose declared VRAM plus the 3 GiB reserve exceeds the card (LANE_VRAM_GB) is never tried.
  eidolon's RX 5600 XT is for basic renders only: never a fallback.
Never moved: exclusive tasks, anything in a timing job (a timing never falls back), tasks that named
their card (`gpu_fallback = false`: `cargo-slot.sh` with SLOT_GPU=5090, benches, merge checks given
--gpu). The moved task's spec names the new lane from launch on (selector, CUBARIUM_TEST_GPU_LANE), so
every guard of that lane applies unchanged; `meta.gpu_moved` records where it came from and why, and a
retry asks for the 5090 again.
"""

from collections import deque
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess

from dataclasses import replace
import time

from .core import (GPU_DEVICES, Task, gpu_device_id, gpu_lane, gpu_vendor, refuse_basic_timing, remote_lane,
                   validate_gpu)
from .hosts import could_ever_fit

DEFAULT_GPU_PACKAGES = ("cubarium-gpu", "cubarium", "cubarium-godot")  # the latter two run GPU tests when a device is present
XID = re.compile(r"NVRM: Xid")
# An amdgpu fault in the kernel log: a ring timeout ("[drm:amdgpu_job_timedout [amdgpu]] *ERROR* ring gfx_0.0.0
# timeout", or with the device prefix), a reset ("amdgpu 0000:03:00.0: amdgpu: GPU reset begin!"), a VM page
# fault, a hang, or an amdgpu line saying something failed. Word bounds: "(default)" is no fault.
AMDGPU_FAULT = re.compile(r"(?i)^(?=.*\bamdgpu).*?(?:\bring\s+\S+\s+timeout\b|\bgpu\s+reset\b|\bgpu\s+recover"
                          r"|\bpage\s+fault\b|\bgpu\s+hang\b|\bfailed\b)")
# The vendor's kernel fault line: what holds a lane on that vendor's card.
FAULTS = {"nvidia": XID, "amd": AMDGPU_FAULT}
PCI_DEVICE = re.compile(r"\b([0-9a-fA-F]{4}:[0-9a-fA-F]{2}:[0-9a-fA-F]{2})\.[0-7]\b")
DEVICE_LOST = re.compile(r"(?i:device\s+(?:is\s+)?lost)|VK_ERROR_DEVICE_LOST|DeviceLost")
SOURCE_GPU = re.compile(r"\bcubarium_gpu\b|\bsink::gpu\b|\bwgpu\b")

SEPARATORS = re.compile(r"\n|;|&&|\|\||\||&|\]\s*,\s*\[|\)\s*,\s*\(")
PUNCT = re.compile(r"[\"'`,\[\](){}$<>\\]")
GODOT = re.compile(r"godot(?:\d+(?:\.\d+)*)?(?:\.sh|\.x86_64)?|Godot_v[\w.-]+")
GODOT_OPT_OUT = ("--import", "--no-gpu", "--version", "--help", "--doctool", "--export-release",
                 "--export-debug", "--export-pack")
SHELLS = ("bash", "sh", "dash", "zsh")
GPU_FLAGS = ("--gpu-target", "--gpu-capture", "--gpu-index")
GPU_ON = re.compile(r"(?i)gpu=(?:on|true|1|yes)")
BLENDER_RENDER = ("-f", "-a", "--render-frame", "--render-anim", "--render-output")
EXAMPLE_PATH = re.compile(r"(?:^|/)target/(?:[^/\s]+/)+examples/([A-Za-z0-9_]+)$")
MAX_SCRIPT_BYTES = 1 << 20
MAX_DEPTH = 3


# ----------------------------------------------------------------------------- inference

def strip_comments(text):
    """Shell comments: a `#` at the start of a word, to the end of its line."""
    return "\n".join(re.sub(r"(^|\s)#.*$", r"\1", line) for line in text.splitlines())


def tokens(text):
    return PUNCT.sub(" ", text).split()


def segments(text):
    """Command-ish pieces of a text: split at shell separators and list boundaries, then again before
    every `cargo` word (a Python list of commands on one line)."""
    for piece in SEPARATORS.split(text):
        current = []
        for token in tokens(piece):
            if Path(token).name == "cargo" and current:
                yield current
                current = []
            current.append(token)
        if current:
            yield current


class Scan:
    """One inference pass: the signals found, with script reads bounded and cached."""

    def __init__(self, cwd=None, packages=DEFAULT_GPU_PACKAGES, repo=None):
        self.cwd = Path(cwd) if cwd else None
        self.repo = Path(repo) if repo else None
        self.packages = tuple(packages)
        self.signals = []
        self.source_signals = []
        self.gpu_off = False
        self.seen = set()

    def add(self, signal, source=False):
        target = self.source_signals if source else self.signals
        if signal not in target:
            target.append(signal)

    def path(self, token):
        path = Path(token).expanduser()
        if not path.is_absolute():
            if self.cwd is None:
                return None
            path = self.cwd / path
        return path

    # ---- argv lists (exact tokens; `-c` code and scripts as text)
    def argv(self, argv, depth=0):
        argv = [str(a) for a in argv]
        godot, opted = self.words(argv, depth)
        if godot and not opted:
            self.add("godot")
        for index, arg in enumerate(argv):
            if arg == "-c" and index + 1 < len(argv) and index > 0:
                self.text(argv[index + 1], depth + 1)
        self.scripts(argv, depth)

    def env(self, env):
        self.words([f"{k}={v}" for k, v in (env or {}).items()], 0)

    def text(self, text, depth=0):
        if depth > MAX_DEPTH:
            return
        text = strip_comments(text)
        godot_cmds, godot_out = 0, 0
        for words in segments(text):
            godot, opted = self.words(words, depth)
            godot_cmds += godot
            godot_out += godot and opted
            self.scripts(words, depth)
        if godot_cmds and godot_out < godot_cmds:
            self.add("godot")
        if "bpy.ops.render.render" in text:
            self.add("blender render")

    def words(self, words, depth):
        """Signals in one command's words. Returns (names godot, godot opted out) for the caller."""
        names_godot = False
        opted = any(w in GODOT_OPT_OUT or w.startswith("--export-") for w in words) or any(
            w == "--rendering-driver" and n == "dummy" for w, n in zip(words, words[1:])) or \
            "--rendering-driver=dummy" in words
        for index, word in enumerate(words):
            base = Path(word).name
            nxt = words[index + 1] if index + 1 < len(words) else ""
            if word == "--gpu" or word.startswith("--gpu="):
                self.add("--gpu")
            elif word in GPU_FLAGS or word.split("=", 1)[0] in GPU_FLAGS:
                self.add(word.split("=", 1)[0])
            elif GPU_ON.fullmatch(word):
                self.add("gpu=on")
            elif word.lower() == "gpu=off":
                self.gpu_off = True
            elif (word == "--sink" and nxt == "gpu") or word == "--sink=gpu":
                self.add("--sink gpu")
            elif word.startswith(("CUBARIUM_GODOT_GPU=", "CUBARIUM_GPU=")):
                self.add(word.split("=", 1)[0])
            elif base == "nvidia-smi":
                self.add("nvidia-smi")
            elif GODOT.fullmatch(base):
                names_godot = True
            elif base == "blender" and any(w in BLENDER_RENDER or w.startswith("--render-") for w in words[index:]):
                self.add("blender render")
            elif base == "cargo":
                self.cargo(words[index:])
            match = EXAMPLE_PATH.search(word)
            if match:
                self.example(match[1], None)
        return names_godot, opted

    def scripts(self, words, depth):
        """A shell script the words run: `bash [-flags] FILE` or a `.sh` command."""
        if depth >= MAX_DEPTH or not words:
            return
        candidates = []
        if Path(words[0]).name in SHELLS:
            rest = words[1:]
            while rest and rest[0].startswith("-"):
                if rest[0] == "-c":
                    rest = []
                    break
                rest = rest[1:]
            if rest:
                candidates.append(rest[0])
        for word in words:
            if word.endswith(".sh"):
                candidates.append(word)
        for candidate in candidates:
            path = self.path(candidate)
            if path is None or "{" in candidate:
                continue
            try:
                key = path.resolve()
                if key in self.seen or not path.is_file() or path.stat().st_size > MAX_SCRIPT_BYTES:
                    continue
                self.seen.add(key)
                text = path.read_text(errors="replace")
            except OSError:
                continue
            self.text(text, depth + 1)

    # ---- cargo
    def cargo(self, words):
        rest = [w for w in words[1:]]
        index = 0
        while index < len(rest) and (rest[index].startswith("-") or rest[index].startswith("+")):
            index += 1
        if index >= len(rest):
            return
        sub = rest[index]
        args = rest[index + 1:]
        if sub == "nextest":
            plain = [a for a in args if not a.startswith("-")]
            if not plain or plain[0] not in ("run", "r"):
                return
            mode = "test"
        elif sub in ("test", "t", "bench"):
            mode = "test"
        elif sub in ("run", "r"):
            mode = "run"
        else:
            return   # check, build, clippy, doc, fmt...: compiles only
        if "--" in args:
            args = args[:args.index("--")]
        if mode == "test" and "--no-run" in args:
            return   # `cargo test --no-run`, `cargo nextest run --no-run`: compiles only (LAB-UNBLOCK)
        packages, excludes, workspace, manifest, example, features = [], [], False, None, None, []
        for i, arg in enumerate(args):
            value = args[i + 1] if i + 1 < len(args) else None
            if arg in ("-p", "--package") and value:
                packages.append(value)
            elif arg.startswith("--package="):
                packages.append(arg.split("=", 1)[1])
            elif arg.startswith("-p") and len(arg) > 2 and not arg.startswith("--"):
                packages.append(arg[2:])
            elif arg in ("--workspace", "--all"):
                workspace = True
            elif arg == "--exclude" and value:
                excludes.append(value)
            elif arg.startswith("--exclude="):
                excludes.append(arg.split("=", 1)[1])
            elif arg == "--manifest-path" and value:
                manifest = value
            elif arg == "--example" and value:
                example = value
            elif arg in ("--features", "-F") and value:
                features += re.split(r"[ ,]+", value)
            elif arg.startswith("--features="):
                features += re.split(r"[ ,]+", arg.split("=", 1)[1])
        gpu = [p for p in packages if p in self.packages]
        if mode == "run":
            if gpu:
                self.add(f"cargo run -p {gpu[0]}")
            if example:
                self.example(example, packages[0] if packages else None)
            return
        if any(f.split("/")[-1] == "rtx" for f in features):
            self.add("cargo test --features rtx")
        if gpu:
            self.add(f"cargo test -p {gpu[0]}")
        elif workspace and not any(p in excludes for p in self.packages):
            self.add("cargo test --workspace (includes " + ", ".join(self.packages) + ")")
        elif not packages and not workspace and self.default_is_gpu(manifest):
            self.add("cargo test of the workspace root (includes " + ", ".join(self.packages) + ")")

    def default_is_gpu(self, manifest):
        """A bare `cargo test` in a virtual workspace root tests every member."""
        path = self.path(manifest) if manifest else (self.cwd / "Cargo.toml" if self.cwd else None)
        try:
            text = path.read_text() if path else ""
        except OSError:
            return False
        name = re.search(r'(?m)^\[package\][^\[]*?^name\s*=\s*"([^"]+)"', text)
        if name:
            return name[1] in self.packages
        if "[workspace]" not in text or "default-members" in text:
            return False
        members = re.search(r"(?s)members\s*=\s*\[(.*?)\]", text)
        return bool(members) and any(re.search(rf'["/]{re.escape(p)}"', members[1]) for p in self.packages)

    # ---- binaries
    def example(self, name, package, tree=None, commit=None):
        """An example (or src/bin) source that uses the GPU. From the working tree (cwd, else the repo),
        or from a pinned commit with git."""
        text = None
        for root in dict.fromkeys(t for t in (tree, self.cwd, self.repo) if t):
            # A pinned commit is readable from any worktree of the repo (shared objects), even a
            # removed one's: try the binary's tree, then the job's cwd, then labd's checkout.
            text = example_source(name, package, root, commit) if Path(root).is_dir() else None
            if text is not None or not commit:
                break
        if text and SOURCE_GPU.search(text):
            self.add(f"binary {name} uses the GPU (source names cubarium_gpu / sink::gpu / wgpu)", source=True)

    def result(self):
        return self.signals + ([] if self.gpu_off else self.source_signals)


def example_source(name, package, tree, commit=None):
    if not tree or not re.fullmatch(r"[A-Za-z0-9_-]+", name or ""):
        return None
    tree = Path(tree)
    dirs = [f"crates/{package}"] if package else []
    relative = [f"{d}/{kind}/{name}{suffix}" for d in dirs or ["crates/*"]
                for kind in ("examples", "src/bin") for suffix in (".rs", "/main.rs")]
    if commit:
        for path in relative:
            if "*" in path:
                continue
            try:
                done = subprocess.run(["git", "-C", str(tree), "show", f"{commit}:{path}"], capture_output=True,
                                      text=True, timeout=10, stdin=subprocess.DEVNULL)
            except (OSError, subprocess.TimeoutExpired):
                return None
            if done.returncode == 0:
                return done.stdout
        if dirs:
            return None
        try:
            listed = subprocess.run(["git", "-C", str(tree), "ls-tree", "-r", "--name-only", commit, "--", "crates"],
                                    capture_output=True, text=True, timeout=10, stdin=subprocess.DEVNULL).stdout
        except (OSError, subprocess.TimeoutExpired):
            return None
        for path in listed.splitlines():
            if re.search(rf"/(examples|src/bin)/{re.escape(name)}(\.rs|/main\.rs)$", path):
                return example_source(name, path.split("/")[1], tree, commit)
        return None
    for pattern in relative:
        for path in sorted(tree.glob(pattern)):
            try:
                return path.read_text(errors="replace")
            except OSError:
                continue
    return None


def gpu_packages(ctx):
    inventory = getattr(ctx, "inventory", None)
    return tuple(inventory.get("gpu_packages", DEFAULT_GPU_PACKAGES)) if inventory else DEFAULT_GPU_PACKAGES


def spec_signals(spec, ctx):
    """GPU signals of a validated spec: argv / command / remote_argv / env, scripts they run, and the
    command kind's pinned binary."""
    cwd = spec.get("repo") if spec.get("kind") == "cargo-test" else spec.get("cwd")
    if cwd and "{" not in str(cwd):
        cwd = ctx.path(spec, cwd)
    else:
        cwd = spec.get("_cwd") or getattr(ctx, "repo", None)
    scan = Scan(cwd, gpu_packages(ctx), getattr(ctx, "repo", None))
    for key in ("argv", "command", "remote_argv", "resume_argv"):
        value = spec.get(key)
        if isinstance(value, list) and all(isinstance(a, str) for a in value):
            scan.argv(value)
    if isinstance(spec.get("env"), dict):
        scan.env(spec["env"])
    binary = spec.get("binary")
    if isinstance(binary, dict) and binary.get("commit"):
        name = binary.get("example") or binary.get("bin") or binary.get("name")
        scan.example(name, binary.get("package"), binary.get("tree"), binary.get("commit"))
    return scan.result()


def task_signals(task, ctx):
    """The same inference on one planned task (a safety net for kinds and spawned tasks). Only the task's
    own cwd: a task without one (cargo-test's snaprun runs in a snapshot of another tree) has no known
    workspace root, so a bare `cargo test` there is judged at the spec (apply_spec), not here."""
    scan = Scan(task.cwd, gpu_packages(ctx), getattr(ctx, "repo", None))
    scan.argv(task.argv)
    scan.env(task.env)
    return scan.result()


def apply_spec(spec, ctx):
    """Set `gpu = true` on a spec that touches the GPU, or record an explicit `gpu = false` opt-out.
    Idempotent (the daemon validates a submitted spec again). Returns a note for `lab submit`, or None."""
    validate_gpu(spec.get("gpu"), spec.get("vram_gb"), spec.get("env"), spec.get("gpu_share", False))
    refuse_basic_timing(spec)
    if remote_lane(gpu_lane(spec.get("gpu"))):
        spec["gpu_share"] = True
    if "_gpu" in spec:
        return None
    declared = spec.get("gpu")
    signals = spec_signals(spec, ctx)
    if declared is False:
        spec["_gpu"] = dict(source="opt-out", signals=signals)
        return f"gpu = false (declared): labd will not flag it; GPU signals overridden: {', '.join(signals)}" \
            if signals else None
    if declared:
        spec["_gpu"] = dict(source="declared", signals=signals)
        return None
    if not signals:
        return None
    hosts = spec.get("hosts")
    inventory = getattr(ctx, "inventory", None)
    if inventory and isinstance(hosts, list) and hosts:
        named = [h for h in inventory.hosts.values() if h.name in hosts or h.kind in hosts]
        if all(h.gpu_slots < 1 for h in named) and ("ec2" in hosts or named):
            raise ValueError(f"this job touches the GPU ({', '.join(signals)}) but its hosts {hosts} have no GPU "
                             "slot; run it on a GPU host, or set gpu = false if it really never uses the GPU")
    spec["gpu"] = True
    validate_gpu(True, env=spec.get("env"))
    spec["_gpu"] = dict(source="inferred", signals=signals)
    return (f"gpu = true set by labd (any card, shared under the default VRAM budget; set gpu = false to opt out): "
            f"{', '.join(signals)}")


# ----------------------------------------------------------------------------- amdgpu VRAM

AMD_SYSFS_FILES = ("vendor", "device", "mem_info_vram_total", "mem_info_vram_used")


def amd_sysfs(host, lane):
    """The sysfs directory of `lane`'s card on `host`, from its hosts.toml gpu_pci_buses address."""
    bus = host.gpu_pci_buses.get(lane)
    if not bus:
        raise ValueError(f"no gpu_pci_buses entry for the {lane} lane on {host.name}")
    bus = bus.lower()
    return f"/sys/bus/pci/devices/{bus if re.search(r'[.][0-7]$', bus) else bus + '.0'}"


def amd_free_gib(text, lane, path):
    """Free GiB from `cat vendor device mem_info_vram_total mem_info_vram_used` output."""
    values = text.split()
    if len(values) != 4:
        raise ValueError(f"invalid amdgpu sysfs reading at {path}")
    vendor, device = (v.lower().removeprefix("0x") for v in values[:2])
    if (vendor, device) != gpu_device_id(lane):
        raise ValueError(f"the card at {path} is {vendor}:{device}, not the {lane} lane's "
                         + ":".join(gpu_device_id(lane)))
    try:
        total, used = int(values[2]), int(values[3])
    except ValueError:
        raise ValueError(f"invalid amdgpu VRAM reading at {path}") from None
    if total <= 0 or not 0 <= used <= total:
        raise ValueError(f"invalid amdgpu VRAM reading at {path}: {used} of {total} bytes used")
    return (total - used) / 1024**3


# ----------------------------------------------------------------------------- kernel log

class JournalSource:
    """`journalctl -k -f -n 0`: new kernel lines only, read without blocking."""
    name = "journalctl -k"

    def __init__(self, argv=None):
        self.argv = argv or ["journalctl", "-k", "-f", "-n", "0", "-o", "short-iso", "--no-pager", "-q"]
        self.proc = None
        self.buf = b""

    def open(self):
        if not shutil.which(self.argv[0]):
            raise OSError(f"{self.argv[0]} not found")
        probe = subprocess.run([self.argv[0], "-k", "-n", "1", "-q", "--no-pager"], capture_output=True,
                               timeout=15, stdin=subprocess.DEVNULL)
        if probe.returncode or not probe.stdout.strip():
            raise OSError("journalctl shows no kernel messages to this user (needs the systemd-journal, "
                          "adm or wheel group)")
        self.proc = subprocess.Popen(self.argv, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                     stdin=subprocess.DEVNULL)
        os.set_blocking(self.proc.stdout.fileno(), False)

    def read(self):
        """New complete lines; raises EOFError once the follower has ended."""
        chunks = []
        while True:
            try:
                data = os.read(self.proc.stdout.fileno(), 65536)
            except BlockingIOError:
                break
            if not data:
                self.buf += b"".join(chunks)
                raise EOFError("journalctl exited")
            chunks.append(data)
        self.buf += b"".join(chunks)
        *lines, self.buf = self.buf.split(b"\n")
        return [line.decode(errors="replace") for line in lines]

    def close(self):
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
        self.proc = None


class SshJournalSource:
    """Bounded, cursor-based kernel reads over the host's existing SSH transport."""
    name = "ssh journalctl -k"

    def __init__(self, transport, cursor=None):
        self.transport = transport
        self.cursor = cursor

    def open(self):
        if self.cursor is None:
            self._read(tail=True)  # Start at the current tail, never replay historical faults.

    def _read(self, tail=False):
        args = ["journalctl", "-k", "-q", "--no-pager", "-o", "cat", "--show-cursor"]
        args += ["-n", "1"] if tail else ["--after-cursor", self.cursor, "-n", "+256"]
        done = self.transport.run(shlex.join(args) + "\n", timeout=5)
        if done.returncode:
            raise OSError(done.stderr.strip() or "remote kernel journal unavailable")
        lines = done.stdout.splitlines()
        cursor = next((line.removeprefix("-- cursor: ") for line in reversed(lines)
                       if line.startswith("-- cursor: ")), None)
        if not cursor:
            raise OSError("remote kernel journal returned no cursor (check journal permissions)")
        self.cursor = cursor
        return [] if tail else [line for line in lines if not line.startswith("-- cursor: ")]

    def read(self):
        return self._read()

    def close(self):
        pass


class KmsgSource:
    """/dev/kmsg from its end (kernel.dmesg_restrict may refuse it)."""
    name = "/dev/kmsg"

    def __init__(self, path="/dev/kmsg"):
        self.path = path
        self.fd = None

    def open(self):
        self.fd = os.open(self.path, os.O_RDONLY | os.O_NONBLOCK)
        os.lseek(self.fd, 0, os.SEEK_END)

    def read(self):
        lines = []
        while True:
            try:
                record = os.read(self.fd, 8192)
            except BlockingIOError:
                break
            except BrokenPipeError:   # records overwritten before we read them: carry on
                continue
            if not record:
                break
            text = record.decode(errors="replace")
            lines.append(text.split(";", 1)[-1].splitlines()[0] if text else "")
        return lines

    def close(self):
        if self.fd is not None:
            os.close(self.fd)
        self.fd = None


class KernelWatch:
    """The first source that opens, reopened `retry_s` after it fails or ends. `state()` says which."""

    def __init__(self, mode="auto", retry_s=60, sources=None):
        self.mode = mode
        self.retry_s = retry_s
        if sources is not None:
            self.factories = sources
        else:
            self.factories = {"auto": [JournalSource, KmsgSource], "journal": [JournalSource],
                              "kmsg": [KmsgSource]}.get(mode, [])
        self.source = None
        self.next_try = 0
        self.status = dict(state="off" if not self.factories else "starting", source=None, error=None)

    def poll(self, now):
        if not self.factories:
            return []
        if self.source is None:
            if now < self.next_try:
                return []
            errors = []
            for factory in self.factories:
                source = factory()
                try:
                    source.open()
                except Exception as error:  # noqa: BLE001
                    errors.append(f"{source.name}: {error}")
                    continue
                self.source = source
                self.status = dict(state="watching", source=source.name, error="; ".join(errors) or None)
                break
            else:
                self.next_try = now + self.retry_s
                self.status = dict(state="unavailable", source=None, error="; ".join(errors))
                return []
        try:
            return self.source.read()
        except Exception as error:  # noqa: BLE001 - the follower ended: reopen later
            self.close()
            self.next_try = now + self.retry_s
            self.status = dict(state="unavailable", source=None, error=f"kernel log ended: {error}")
            return []

    def state(self):
        return dict(self.status)

    def close(self):
        if self.source is not None:
            try:
                self.source.close()
            except Exception:  # noqa: BLE001
                pass
        self.source = None


# ----------------------------------------------------------------------------- the guard

HOLD_KEY = "gpu-hold"       # lane holds of older labd versions: cleared at start, never set again
FAULTS_KEY = "gpu-faults"   # the newest recorded faults (notes only)
FAULT_NOTES = 20            # how many are kept
FAULT_NOTE_H = 24           # `lab status` shows those of the last day
SAMPLE_MISS_S = 120  # how long a remote card may stay unreadable before its tasks are stopped
WATCH_KEY = "gpu-watch"
SCAN_KEY = "gpu-logscan"
SCAN_CHUNK = 4 << 20


# An idle exclusive holder (LAB-IDLE, 2026-12-07; Wrysk: "labd is not doing a very good job of allocating
# compute"): a cargo-test asking for any card held the 5090 alone for 7,885 s, mostly at 0 % use, while GPU
# work waited two hours behind it. Exclusivity exists so timings are clean; a holder that is not using its
# card has nothing to protect. So once an exclusive holder's own processes have averaged under
# [lab] gpu_idle_join_sm % SM and held under gpu_idle_join_vram_gb GiB for gpu_idle_join_min minutes
# (sampled every IDLE_SAMPLE_S while a GPU task waits for its card or a shared task already runs beside
# it), shared tasks may start beside it within the lane's VRAM budget and gpu_share_max. A task of a
# timing job is never joined (its time cap applies as before). gpu_idle_join_min = 0 turns joining off;
# the wait reason stays.
IDLE_KEY = "gpu-idle-exclusive"
IDLE_SAMPLE_S = 30
IDLE_JOIN_MIN = 10        # [lab] gpu_idle_join_min: minutes of idle before shared tasks may join (0: never)
IDLE_JOIN_SM = 10         # [lab] gpu_idle_join_sm: the holder's average SM % under which it is idle
IDLE_JOIN_VRAM_GB = 2     # [lab] gpu_idle_join_vram_gb: the most GiB the holder's processes may hold


FALLBACK_FROM = "5090"
FALLBACK_LANES = ("5080", "3080ti", "3070")   # in this order; eidolon's 5600xt never
LANE_VRAM_GB = {"5080": 16, "3080ti": 16, "3070": 8}   # the cards' memory: a declared peak beyond it never moves
REMOTE_AFTER_S = 90   # [lab] gpu_fallback_remote_after_s
ALLOW_5080 = "/build/cubarium-tools/allow-5080"   # [lab] gpu_5080_allow_file: the 5080 is open to agents
# Wrysk 2026-12-13: "if my pc is idle then the 5080 is always free". hypridle touches this file when the
# desktop has had no input for 5 minutes and removes it on input (~/.config/hypr/hypridle.conf). While it
# exists and hypridle runs, the 5080 needs no allow marker, the Godot app does not close it, and it is
# shared like the 5090 (Host.display_shared). Wrysk's own compute there (in_use) still closes it, the
# VRAM reserve and watchdog still apply, and a timing still never lands there. Coming back stops nothing:
# running tasks finish, and new work follows the rules above again.
DESKTOP_IDLE = "$XDG_RUNTIME_DIR/desktop-idle"   # [lab] desktop_idle_file


DEFAULT_VRAM_GB = 5   # [lab] gpu_default_vram_gb: the budget of an any-card task that declared none, off the 5090
ANY_CARD_REMOTE_AFTER_S = 20   # [lab] gpu_any_card_remote_after_s: only while an IDLE holder is asked to release


def in_timing_job(task, job_spec=None):
    kind = str(task.meta.get("kind") or (job_spec or {}).get("kind") or "")
    return bool(task.meta.get("timing") or task.meta.get("timing_for")
                or "timing" in (job_spec or {}) or "timing" in kind)


def any_card(task, job_spec=None):
    """LAB-ANY-GPU (Wrysk 2026-12-06: "they shouldnt even be asking for a specific card.. the jobs
    should just be assigned"): a task that asked for a card without naming one (`gpu = true`, as labd's
    own GPU inference marks it too), outside any timing job, that did not opt out (`gpu_fallback =
    false`). labd gives it the first card that can run it now (GpuGuard.any_card_refusal, fallback),
    exclusive or shared. A card name ("5090", "5080", ...) is a request for that card: today's rules."""
    return bool(task.gpu is True and task.gpu_fallback and not task.meta.get("gpu_moved")
                and not in_timing_job(task, job_spec))


def may_move(task, job_spec=None):
    """The fixed half of the fallback: an any-card task, or a shared task naming the 5090 outside any
    timing job that did not opt out (the 2026-12-04 rule, kept for specs that name the 5090)."""
    if any_card(task, job_spec):
        return True
    return bool(task.gpu and gpu_lane(task.gpu) == FALLBACK_FROM and task.gpu_share and task.gpu_fallback
                and not task.meta.get("gpu_moved") and not in_timing_job(task, job_spec))


def moved_task(task, why, lane="5080", vram_gb=None, display_shared=False):
    """The task as `lane` runs it: that lane's contract (the 5080 exclusive unless `display_shared`, Wrysk
    being away; a remote lane shared) and selector, the original kept. `vram_gb`: the budget it runs under
    there when it declared none."""
    select = task.env.get("MESA_VK_DEVICE_SELECT")
    # Hosted device fixtures refuse another card unless the test lane is named as well.
    env = dict(task.env, MESA_VK_DEVICE_SELECT=GPU_DEVICES[lane], CUBARIUM_TEST_GPU_LANE=lane)
    record = dict(gpu=task.gpu, gpu_share=task.gpu_share, select=select, why=why, lane=lane,
                  test_lane=task.env.get("CUBARIUM_TEST_GPU_LANE"), vram_gb=task.vram_gb)
    share = remote_lane(lane) or (lane == "5080" and display_shared and task.gpu_share)
    return replace(task, gpu=lane, gpu_share=share, env=env, vram_gb=task.vram_gb or vram_gb,
                   meta=dict(task.meta, gpu_moved=record))


def unmoved_task(task):
    """A moved task back on its own request (a requeued attempt decides again)."""
    record = task.meta["gpu_moved"]
    env = dict(task.env)
    env.pop("MESA_VK_DEVICE_SELECT", None)
    env.pop("CUBARIUM_TEST_GPU_LANE", None)
    if record.get("select") is not None:
        env["MESA_VK_DEVICE_SELECT"] = record["select"]
    if record.get("test_lane") is not None:
        env["CUBARIUM_TEST_GPU_LANE"] = record["test_lane"]
    meta = {k: v for k, v in task.meta.items() if k not in ("gpu_moved", "gpu_given")}
    return replace(task, gpu=record["gpu"], gpu_share=record["gpu_share"], env=env,
                   vram_gb=record.get("vram_gb", task.vram_gb), meta=meta)


def moved_note(task):
    """Which card the task was given and why (its running reason, `lab gpu status`)."""
    moved = task.meta.get("gpu_moved")
    if moved and moved.get("gpu") is True:
        return f"given the {moved.get('lane', '5080')} (asked for any card): {moved['why']}"
    if moved:
        return f"moved from the {FALLBACK_FROM} to the {moved.get('lane', '5080')}: {moved['why']}"
    given = task.meta.get("gpu_given")
    return f"given the {given} (asked for any card)" if given else None


# ----------------------------------------------------------------------------- in use outside labd
# Wrysk 2026-12-06: "if i run something, it should implicitly get put into labd as like 'in use'".
# One probe per host (nvidia-smi over the host's own transport: a local shell or ssh) lists every
# process on each NVIDIA card with its SM share and memory; a process whose environment lacks labd's
# LABD_TASK=1 (labkit/taskwrap.py sets it in every task) is the owner's. A card whose outside
# processes together use at least [lab] gpu_in_use_sm % SM, or whose ComfyUI queue is busy (labkit/
# evict.py, the same reading the release uses), is in use, and stays so for [lab] gpu_in_use_hold_s
# after the last such sample, so labd does not jump in between two ComfyUI steps. Memory alone is not
# use: an idle holder is asked to release it (evict.py) and VRAM admission counts what is free.
IN_USE_KEY = "gpu-in-use"
IN_USE_SM = 40          # [lab] gpu_in_use_sm: % SM of outside processes on one card that is "in use"
IN_USE_HOLD_S = 120     # [lab] gpu_in_use_hold_s
IN_USE_LOCAL_S = 5      # sampling period on a local host
IN_USE_REMOTE_S = 20    # ... on an ssh host (one ssh call)
UTIL_IDLE_PCT = 5       # a card's whole utilisation under this is idle (labkit/runwatch.py `idle` events)
OWNER = "Wrysk"

IN_USE_PROBE = r'''
import json, subprocess
def run(argv):
    try:
        done = subprocess.run(argv, capture_output=True, text=True, timeout=8)
    except Exception as error:
        return None, str(error)
    if done.returncode:
        return None, (done.stderr.strip() or "exit %d" % done.returncode)[:200]
    return done.stdout, None
gpus, error = run(["nvidia-smi", "--query-gpu=index,pci.bus_id,utilization.gpu,memory.used,memory.total",
                   "--format=csv,noheader,nounits"])
pmon, pmon_error = run(["nvidia-smi", "pmon", "-c", "1", "-s", "um"])
ours = []
for line in (pmon or "").splitlines():
    cols = line.split()
    if len(cols) > 1 and cols[1].isdigit():
        try:
            with open("/proc/%s/environ" % cols[1], "rb") as stream:
                if b"LABD_TASK=1" in stream.read().split(b"\0"):
                    ours.append(int(cols[1]))
        except OSError:
            pass
print(json.dumps(dict(gpus=gpus, pmon=pmon, ours=sorted(set(ours)), error=error or pmon_error)))
'''


def never_there(task, host):
    """Why `task` can never run on `host` (could_ever_fit is false), for a lane-by-lane wait reason."""
    from .hosts import local_need, missing_tools
    need = local_need(task)
    if need and host.kind != "local":
        return f"{host.name} cannot run it: it needs this machine ({need})"
    if task.mem_gb > host.max_mem_gb:
        return f"{host.name} cannot run it: {task.mem_gb:g} GB memory over its {host.max_mem_gb:g} GB"
    if task.threads > host.thread_limit(task):
        return f"{host.name} cannot run it: {task.threads} threads over its {host.thread_limit(task)}"
    gap = missing_tools(task, host)
    if gap:
        return f"{host.name} cannot run it: lacks {', '.join(sorted(gap))}"
    return f"{host.name} cannot run it (a host pin or its arch)"


def bus_key(text):
    """"00000000:01:00.0" (nvidia-smi) and "0000:01:00" (hosts.toml) both as "01:00"."""
    parts = str(text).lower().strip().removesuffix(".0").split(":")
    return ":".join(parts[-2:])


def lane_use(sample, host):
    """{lane: dict(sm, mb, names, util)} for the outside (not labd's) processes on each NVIDIA lane of
    `host`, from one IN_USE_PROBE `sample`. A lane is matched by its PCI bus (host.gpu_pci_buses); a
    host with one NVIDIA lane takes the only card. Unreadable parts give no entry (unknown is not use)."""
    lanes = [lane for lane in host.gpu_names if gpu_vendor(lane) == "nvidia"]
    buses = {bus_key(address): lane for lane, address in host.gpu_pci_buses.items() if lane in lanes}
    by_index = {}
    for line in (sample.get("gpus") or "").splitlines():
        cols = [c.strip() for c in line.split(",")]
        if len(cols) < 5:
            continue
        lane = buses.get(bus_key(cols[1])) or (lanes[0] if len(lanes) == 1 else None)
        if lane:
            util = float(cols[2]) if cols[2].replace(".", "", 1).isdigit() else None   # "[N/A]": unknown
            by_index[cols[0]] = lane
            by_index.setdefault(("util", lane), util)
    header, use = None, {}
    ours = set(sample.get("ours") or ())
    for line in (sample.get("pmon") or "").splitlines():
        cols = line.split()
        if not cols:
            continue
        if cols[0] == "#":
            if header is None:
                header = cols[1:]
            continue
        if header is None or len(cols) < len(header) or not cols[1].isdigit():
            continue
        row = dict(zip(header[:-1], cols[:len(header) - 1]))
        lane = by_index.get(cols[0])
        if lane is None or int(cols[1]) in ours:
            continue
        entry = use.setdefault(lane, dict(sm=0.0, mb=0.0, names={}, util=by_index.get(("util", lane))))
        number = lambda key: float(row[key]) if row.get(key, "-").replace(".", "", 1).isdigit() else 0.0  # noqa: E731
        sm, mb = number("sm"), number("fb")
        name = " ".join(cols[len(header) - 1:]) or "?"
        entry["sm"] += sm
        entry["mb"] += mb
        entry["names"][name] = entry["names"].get(name, 0.0) + sm + mb / 1e6
    for lane in set(by_index.values()) - set(use):
        if isinstance(lane, str):
            use[lane] = dict(sm=0.0, mb=0.0, names={}, util=by_index.get(("util", lane)))
    for entry in use.values():
        entry["sm"] = min(100.0, entry["sm"])
        entry["names"] = [n for n, _ in sorted(entry["names"].items(), key=lambda item: -item[1])][:3]
    return use


def idle_reports(store, now):
    """{"job/name": report} of the fresh idle reports whose running attempt is still the sampled one
    and still exclusive (a report outlives neither its attempt nor two missed samples)."""
    found = {}
    for key, sample in store.kv_get(IDLE_KEY, {}).items():
        if now - sample["at"] > IDLE_SAMPLE_S * 2:
            continue
        job, name = key.split("/", 1)
        row = store.one("SELECT state, started, spec FROM tasks WHERE job=? AND name=?", job, name)
        if row and row["state"] == "running" and row["started"] == sample["started"] \
                and not json.loads(row["spec"]).get("gpu_share"):
            found[key] = sample
    return found


def idle_exclusive_reason(store, host, lane, now):
    """Why a GPU task waits on `lane` of `host`: an exclusive holder idle for the sampled window."""
    for key, sample in idle_reports(store, now).items():
        if sample["host"] != host or sample["lane"] != lane:
            continue
        minutes = sample.get("window_min", IDLE_JOIN_MIN)
        note = "; shared tasks may join it" if sample.get("joinable") else ""
        return f"waiting behind exclusive {key} (GPU {sample['sm']:.0f}% for {minutes:g} min{note})"
    return None


def process_members(root, proc=Path("/proc")):
    """Child session plus descendants, including a renderer orphaned into that session."""
    children, members = {}, {root}
    for entry in proc.iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / "stat").read_text()
            fields = stat[stat.rindex(")") + 2:].split()
            parent, session = int(fields[1]), int(fields[3])
        except (OSError, ValueError, IndexError):
            continue
        pid = int(entry.name)
        children.setdefault(parent, []).append(pid)
        if session == root:
            members.add(pid)
    stack = list(members)
    while stack:
        for pid in children.get(stack.pop(), ()):
            if pid not in members:
                members.add(pid)
                stack.append(pid)
    return members


def pmon_holder(text, members):
    """(SM %, GiB) of only the holder's processes in one `nvidia-smi pmon -s um` sample. A process row
    shows "-" for a metric it had no activity in during the sample (a context resident but idle:
    nvidia-smi prints it so), read as 0. The fb column (MB) is found by the header; a sample without
    one reads 0 GiB. A malformed row, a number out of range or no row at all is unknown (ValueError)."""
    total, mb, seen, fb = 0.0, 0.0, False, None
    for line in text.splitlines():
        columns = line.split()
        if not columns:
            continue
        if columns[0].startswith("#"):
            names = [c.lower() for c in columns[1:]]
            if fb is None and "fb" in names and "pid" in names:
                fb = names.index("fb")
            continue
        if len(columns) < 4 or not columns[0].isdigit():
            raise ValueError("invalid pmon row")
        seen = True
        if columns[1] == "-":  # valid empty device row
            continue
        pid = int(columns[1])
        if pid in members:
            value = 0.0 if columns[3] == "-" else float(columns[3])
            if not 0 <= value <= 100:
                raise ValueError("invalid process SM reading")
            total += value
            if fb is not None and fb < len(columns) and columns[fb] != "-":
                used = float(columns[fb])
                if not 0 <= used < float("inf"):
                    raise ValueError("invalid process memory reading")
                mb += used
    if not seen:
        raise ValueError("no pmon samples")
    return min(100.0, total), mb / 1024


def pmon_sm(text, members):
    """The holder's SM % alone (pmon_holder)."""
    return pmon_holder(text, members)[0]


class GpuGuard:
    """Watches for GPU faults and holds a faulted host's GPU lane (labkit/daemon.py calls it)."""

    def __init__(self, daemon, kernel=None):
        self.d = daemon
        mode = os.environ.get("LABD_GPU_WATCH") or str(daemon.inv.get("gpu_watch", "auto"))
        self.kernel = kernel if kernel is not None else KernelWatch(mode, float(daemon.inv.get("gpu_watch_retry_s", 60)))
        self.offsets = daemon.store.kv_get(SCAN_KEY, {})
        self.reported = None
        self.last_vram = None
        self.remote_kernels = {}
        self.sample_misses = {}  # (host, lane) -> when its VRAM first went unreadable
        self.remote_sources = {}
        self.idle_samples = {}
        self.last_idle = None
        self.vram_short = {}   # (host, lane) -> GiB the last VRAM refusal there lacked
        self.refused_since = {}   # "job/name" -> (first, last) 5090 VRAM refusal of its current streak
        self.use = {}             # (host, lane) -> the newest outside-use reading (in_use_tick)
        self.use_probes = {}      # host -> (future, sampled at)
        self.use_at = {}          # host -> when it was last sampled
        self.clear_holds()

    def clear_holds(self):
        """A fault no longer holds a lane: a hold an older labd left in the store is dropped at start."""
        holds = self.d.store.kv_get(HOLD_KEY, {})
        if not holds:
            return
        for name, hold in holds.items():
            self.d.events.emit("gpu-resumed", host=name, held_s=round(self.d.clock() - hold.get("at", self.d.clock()), 1),
                               reason=hold.get("line"), why="faults no longer hold a lane (cleared at start)")
        self.d.store.kv_set(HOLD_KEY, {})

    def idle_reason(self, task, host):
        return idle_exclusive_reason(self.d.store, host.name, gpu_lane(task.gpu), self.d.clock())

    def idle_settings(self):
        """(window minutes, SM %, GiB) of the idle-holder rule ([lab] gpu_idle_join_*)."""
        get = self.d.inv.get
        return (max(0.0, float(get("gpu_idle_join_min", IDLE_JOIN_MIN))),
                float(get("gpu_idle_join_sm", IDLE_JOIN_SM)), float(get("gpu_idle_join_vram_gb", IDLE_JOIN_VRAM_GB)))

    def joinable(self):
        """{(job, name)} of the running exclusive holders shared tasks may start beside now: fresh idle
        reports (idle_tick) marked joinable, for the attempt still running."""
        return {tuple(key.split("/", 1)) for key, sample in idle_reports(self.d.store, self.d.clock()).items()
                if sample.get("joinable")}

    def default_vram(self):
        return float(self.d.inv.get("gpu_default_vram_gb", DEFAULT_VRAM_GB))

    # ---- in use outside labd (module notes above IN_USE_PROBE)
    def in_use_enabled(self):
        mode = os.environ.get("LABD_GPU_IN_USE") or str(self.d.inv.get("gpu_in_use", "on"))
        return mode != "off"

    def sample_use(self, host):
        """One IN_USE_PROBE on `host` through its transport (a pool thread: no store access)."""
        script = f"python3 -I - <<'LABD_IN_USE'\n{IN_USE_PROBE}\nLABD_IN_USE\n"
        done = self.d.transports[host.name].run(script, timeout=15)
        if done.returncode:
            raise ValueError(done.stderr.strip()[-200:] or "in-use probe failed")
        return json.loads(done.stdout.strip().splitlines()[-1])

    def in_use_tick(self):
        """Start each due host's probe on the daemon's pool, and fold in the finished ones."""
        if not self.in_use_enabled():
            return
        now = self.d.clock()
        for host in self.d.hosts():
            if not any(gpu_vendor(lane) == "nvidia" for lane in host.gpu_names):
                continue
            if host.kind == "ssh" and (not host.up or not host.enabled):
                continue
            if host.kind not in ("local", "ssh") or host.name not in self.d.transports:
                continue
            probe = self.use_probes.get(host.name)
            if probe is not None and probe[0].done():
                del self.use_probes[host.name]
                try:
                    self.record_use(host, probe[0].result(), probe[1])
                except Exception as error:  # noqa: BLE001 - an unreadable card is unknown, never in use
                    self.record_use(host, dict(error=str(error)[:200]), probe[1])
            period = IN_USE_LOCAL_S if host.kind == "local" else IN_USE_REMOTE_S
            if host.name not in self.use_probes and now - self.use_at.get(host.name, -1e18) >= period:
                self.use_at[host.name] = now
                self.use_probes[host.name] = (self.d.pool.submit(self.sample_use, host), now)
        self.publish_use()

    def record_use(self, host, sample, at):
        """Fold one probe of `host` into the per-lane state (also used directly by tests)."""
        threshold = float(self.d.inv.get("gpu_in_use_sm", IN_USE_SM))
        lanes = lane_use(sample, host) if not sample.get("error") or sample.get("pmon") else {}
        for lane in host.gpu_names:
            if gpu_vendor(lane) != "nvidia":
                continue
            key = (host.name, lane)
            old = self.use.get(key, {})
            entry = lanes.get(lane)
            if entry is None:
                self.use[key] = dict(old, at=at, error=sample.get("error") or "no reading for this card",
                                     util_since=None)
                continue
            busy = entry["sm"] >= threshold
            # The whole card's utilisation as a streak of readings (labkit/runwatch.py, a running
            # exclusive holder's idle card): known since `util_since`, last at or over
            # UTIL_IDLE_PCT at `util_high_at`. An unreadable value ends the streak (unknown is not idle).
            util = entry.get("util")
            known = util is not None and old.get("util_since") is not None and not old.get("error")
            self.use[key] = dict(entry, at=at, error=None,
                                 busy_at=at if busy else old.get("busy_at"),
                                 busy=dict(sm=entry["sm"], mb=entry["mb"], names=entry["names"])
                                 if busy else old.get("busy"),
                                 util_since=(old["util_since"] if known else at) if util is not None else None,
                                 util_high_at=at if util is not None and util >= UTIL_IDLE_PCT
                                 else old.get("util_high_at"))

    def in_use(self, host_name, lane):
        """Why the card `lane` on `host_name` is in use outside labd now, or None: an outside program
        computing there (the probe), ComfyUI's queue busy (its evictor's latest reading), within
        [lab] gpu_in_use_hold_s of the last such reading."""
        now = self.d.clock()
        hold = float(self.d.inv.get("gpu_in_use_hold_s", IN_USE_HOLD_S))
        label = f"{host_name}-{lane}"
        comfy = self.d.evictions.holder(host_name, lane, float("inf"))
        if comfy:
            self.use[(host_name, lane)] = dict(self.use.get((host_name, lane), {}), comfy_at=now, comfy=comfy)
            return f"{label} in use by {OWNER}: {comfy}"
        state = self.use.get((host_name, lane)) or {}
        if state.get("comfy_at") is not None and now - state["comfy_at"] <= hold:
            ago = now - state["comfy_at"]
            return f"{label} in use by {OWNER}: {state['comfy']} {ago:.0f} s ago (held {hold:g} s after use)"
        if state.get("busy_at") is None or now - state["busy_at"] > hold:
            return None
        busy = state["busy"]
        text = (f"{label} in use by {OWNER}: {', '.join(busy['names']) or 'a program'}, "
                f"{busy['sm']:.0f} %, {busy['mb'] / 1024:.1f} GB")
        ago = now - state["busy_at"]
        return text + (f" ({ago:.0f} s ago; held {hold:g} s after use)" if ago > 1 else "")

    def publish_use(self):
        """kv gpu-in-use: {lane label: dict(reason, at, sm, mb, names, error)} for `lab status`."""
        shown = {}
        for (host_name, lane), state in sorted(self.use.items()):
            shown[f"{host_name}-{lane}"] = dict(reason=self.in_use(host_name, lane), at=state.get("at"),
                                                sm=state.get("sm"), mb=state.get("mb"),
                                                names=state.get("names"), error=state.get("error"))
        if shown != self.d.store.kv_get(IN_USE_KEY, {}):
            self.d.store.kv_set(IN_USE_KEY, shown)

    def any_card_refusal(self, task, host, usage):
        """Why the 5090 on `host` cannot take an any-card task now, or None. Really free: no labd task
        holding the seat it needs, not in use outside labd (in_use: computing, ComfyUI's queue busy) and,
        for a shared task, the memory admission of a shared task. An exclusive task takes the whole card:
        an idle holder (ComfyUI keeping models) is asked to release at launch, as before (evict.py)."""
        from .hosts import gpu_waiting
        if host.kind != "local" or FALLBACK_FROM not in host.gpu_names:
            return self.admission(task, host, usage)
        if gpu_waiting(task, host, usage):
            return self.idle_reason(task, host) or f"waiting for the GPU on {host.name} (exclusive task or shared count limit)"
        busy = self.in_use(host.name, FALLBACK_FROM)
        if busy:
            return f"waiting: {busy}"
        if task.gpu_share:
            return self.admission(task, host, usage)
        return None

    def sample_holder(self, row, lane):
        """(SM %, GiB) of a running local task's process tree on `lane` (one bounded pmon call)."""
        root = int(json.loads((Path(self.d.lab_dir(row)) / "pid.json").read_text())["child"])
        members = process_members(root)
        if not Path(f"/proc/{root}").exists():
            raise ValueError("task process no longer exists")
        done = subprocess.run(["nvidia-smi", "pmon", "-i", "1" if lane == "5080" else "0",
                               "-s", "um", "-c", "1"], capture_output=True, text=True, timeout=3)
        if done.returncode:
            raise ValueError(done.stderr.strip() or "pmon failed")
        return pmon_holder(done.stdout, members)

    def idle_tick(self):
        """Sample exclusive holders whose card a ready GPU task waits for (or that shared tasks already
        joined), and publish those idle over the window (IDLE_KEY): a wait reason always, and the
        joinable mark that lets shared tasks start beside them (hosts.gpu_waiting, Usage.gpu_joinable)."""
        now = self.d.clock()
        if self.last_idle is not None and now - self.last_idle < IDLE_SAMPLE_S:
            return
        self.last_idle = now
        window_min, sm_max, vram_max = self.idle_settings()
        window_s = (window_min or IDLE_JOIN_MIN) * 60   # 0 turns joining off; the reason keeps the default window
        rows = self.d.store.q("SELECT t.*, j.spec AS js FROM tasks t JOIN jobs j ON t.job=j.id "
                              "WHERE t.state IN ('running','pending') AND j.state='running'")
        states = {(r["job"], r["name"]): r["state"] for r in self.d.store.q("SELECT job, name, state FROM tasks")}
        waiters, beside = [], set()
        for row in rows:
            task = Task.from_dict(json.loads(row["spec"]))
            if row["state"] == "pending" and task.gpu and not json.loads(row["js"]).get("paused") \
                    and all(states.get((row["job"], dep)) == "done" for dep in task.deps):
                waiters.append((row, task))
            elif row["state"] == "running" and task.gpu and task.gpu_share:
                beside.add((row["host"], gpu_lane(task.gpu)))
        active, reports = set(), {}
        from .hosts import could_ever_fit
        from .preempt import frozen_info
        for row in rows:
            task = Task.from_dict(json.loads(row["spec"]))
            host = self.d.host(row["host"])
            if row["state"] != "running" or not task.gpu or task.gpu_share \
                    or not host or host.kind != "local" or frozen_info(row):
                continue
            lane = gpu_lane(task.gpu)
            waiting = (host.name, lane) in beside
            for waiter, other in waiters:
                if waiting:
                    break
                if gpu_lane(other.gpu) != lane or not could_ever_fit(other, host):
                    continue
                previous = other.meta.get("timing_for") or other.meta.get("prebuild")
                if previous:
                    built = self.d.store.one("SELECT host FROM tasks WHERE job=? AND name=?", waiter["job"], previous)
                    if not built or built["host"] != host.name:
                        continue
                waiting = True
            if not waiting:
                continue
            key = (row["job"], row["name"], row["started"])
            active.add(key)
            samples = self.idle_samples.setdefault(key, deque())
            try:
                sm, vram = self.sample_holder(row, lane)
            except (OSError, ValueError, KeyError, subprocess.TimeoutExpired):
                samples.clear()  # unknown is never counted as idle
                continue
            if samples and now - samples[-1][0] > IDLE_SAMPLE_S * 2:
                samples.clear()
            samples.append((now, sm, vram))
            while len(samples) > 1 and samples[1][0] <= now - window_s:
                samples.popleft()
            if now - samples[0][0] < window_s:
                continue
            # Weight by covered wall time rather than the number of daemon ticks.
            points = list(samples)
            average = sum(max(0, b[0] - max(a[0], now - window_s)) * a[1]
                          for a, b in zip(points, points[1:])) / window_s
            held = max(point[2] for point in points)
            if average < sm_max:
                job_spec = json.loads(row["js"] or "{}")
                # A timing is never joined: its clean card is the point of it (its time cap still applies).
                joinable = bool(window_min) and held < vram_max and lane == FALLBACK_FROM \
                    and not in_timing_job(task, job_spec)
                reports[f"{row['job']}/{row['name']}"] = dict(host=host.name, lane=lane,
                    started=row["started"], at=now, sm=average, vram_gb=round(held, 2),
                    window_min=window_s / 60, joinable=joinable)
        self.idle_samples = {key: value for key, value in self.idle_samples.items() if key in active}
        if reports != self.d.store.kv_get(IDLE_KEY, {}):
            self.d.store.kv_set(IDLE_KEY, reports)

    def remote_tick(self):
        """Each up ssh host with its own card (core.REMOTE_GPU_LANES) has its kernel journal read over
        ssh. Each line is checked against each vendor's fault (FAULTS, the vendor of the host's lanes):
        an Xid naming a configured PCI bus (hosts.toml gpu_pci_buses) holds that lane, any other holds
        all of the host's NVIDIA lanes; an amdgpu fault see `amd_fault_lanes`."""
        for host in self.d.hosts():
            lanes = [lane for lane in host.gpu_names if remote_lane(lane)]
            if host.kind != "ssh" or not lanes or not host.up or not host.enabled:
                continue
            if host.name not in self.remote_kernels:
                source = SshJournalSource(self.d.transports[host.name],
                                         self.d.store.kv_get(f"gpu-cursor:{host.name}"))
                self.remote_sources[host.name] = source
                self.remote_kernels[host.name] = KernelWatch(sources=[lambda source=source: source])
            watch = self.remote_kernels[host.name]
            for line in watch.poll(self.d.clock()):
                for lane in self.fault_lanes(host, line, lanes):
                    self.trip(self.lane_key(host.name, lane), "ssh kernel", line)
            source = self.remote_sources[host.name]
            if source.cursor:
                self.d.store.kv_set(f"gpu-cursor:{host.name}", source.cursor)
            self.d.store.kv_set(f"{WATCH_KEY}:{host.name}", dict(watch.state(), at=self.d.clock()))

    @classmethod
    def fault_lanes(cls, host, line, lanes):
        """The lanes among `lanes` a kernel `line` holds: per vendor, that vendor's fault rule."""
        held = []
        for vendor, pattern in FAULTS.items():
            mine = [lane for lane in lanes if gpu_vendor(lane) == vendor]
            if mine and pattern.search(line):
                held += cls.xid_lanes(host, line, mine) if vendor == "nvidia" else cls.amd_fault_lanes(host, line, mine)
        return held

    @staticmethod
    def amd_fault_lanes(host, line, lanes):
        """The AMD lanes an amdgpu fault `line` holds: the lane whose PCI bus (host.gpu_pci_buses) the
        line names; none when it names another device (eidolon's integrated Radeon, which drives the
        desktop, is amdgpu too); all of them when it names no device (older drm lines do not)."""
        named = PCI_DEVICE.search(line)
        if not named:
            return list(lanes)
        bus = named.group(1).lower()
        return [lane for lane in lanes
                if host.gpu_pci_buses.get(lane, "").lower().removesuffix(".0") == bus]

    @staticmethod
    def xid_lanes(host, line, lanes):
        """The lanes among `lanes` an Xid `line` names by PCI bus (host.gpu_pci_buses), else all of them."""
        pci = re.search(r"PCI:([0-9a-fA-F:.]+)", line)
        bus = pci.group(1).lower() if pci else None
        named = [name for name, address in host.gpu_pci_buses.items()
                 if name in lanes and bus and address.lower().removesuffix(".0") == bus.removesuffix(".0")]
        return named or lanes

    # ---- state
    def holds(self):
        return self.d.store.kv_get(HOLD_KEY, {})

    def held(self, host_name):
        return self.holds().get(host_name)

    def noted_lanes(self):
        """The lane keys GPU faults were recorded on (notes only; nothing is held)."""
        return {fault["lane"] for fault in self.d.store.kv_get(FAULTS_KEY, [])}

    @staticmethod
    def lane_key(host_name, lane):
        # Preserve existing 5090 holds across daemon upgrades.
        return host_name if lane == "5090" else f"{host_name}-{lane}"

    def task_key(self, host_name, task):
        return self.lane_key(host_name, gpu_lane(task.gpu))

    @staticmethod
    def free_vram(lane="5080"):
        """MiB from nvidia-smi converted to GiB. Errors close admission."""
        done = subprocess.run(["nvidia-smi", "--query-gpu=memory.free", "-i", "1" if lane == "5080" else "0",
                               "--format=csv,noheader,nounits"], capture_output=True, text=True, timeout=3)
        if done.returncode:
            raise ValueError(done.stderr.strip() or "nvidia-smi failed")
        value = float(done.stdout.strip()) / 1024
        if not 0 <= value < float("inf"):
            raise ValueError("invalid free VRAM reading")
        return value

    def host_free_vram(self, host, lane):
        if host.kind == "local":
            return self.free_vram(lane)
        if gpu_vendor(lane) == "amd":
            return self.amd_free_vram(host, lane)
        done = self.d.transports[host.name].run(
            "nvidia-smi --query-gpu=memory.free -i 0 --format=csv,noheader,nounits\n", timeout=5)
        if done.returncode:
            raise ValueError(done.stderr.strip() or "remote nvidia-smi failed")
        free = float(done.stdout.strip()) / 1024
        if not 0 <= free < float("inf"):
            raise ValueError("invalid remote free VRAM reading")
        return free

    def labd_vram(self, host, lane):
        """GiB labd's own processes (LABD_TASK=1 in their environment, labkit/taskwrap.py) hold on the
        NVIDIA card `lane` of `host` now, read beside its free memory. Anything unreadable is 0: the
        admission then charges every peer's whole declared peak, as before."""
        try:
            if gpu_vendor(lane) != "nvidia":
                return 0.0
            if host.kind == "local":
                done = subprocess.run(["nvidia-smi", "--query-compute-apps=pid,used_memory", "-i",
                                       "1" if lane == "5080" else "0", "--format=csv,noheader,nounits"],
                                      capture_output=True, text=True, timeout=3)
                if done.returncode:
                    return 0.0
                total = 0.0
                for line in done.stdout.splitlines():
                    cols = [c.strip() for c in line.split(",")]
                    if len(cols) != 2 or not cols[0].isdigit() or not cols[1].replace(".", "", 1).isdigit():
                        continue
                    try:
                        with open(f"/proc/{cols[0]}/environ", "rb") as stream:
                            if b"LABD_TASK=1" in stream.read().split(b"\0"):
                                total += float(cols[1])
                    except OSError:
                        continue
                return total / 1024
            done = self.d.transports[host.name].run(
                "nvidia-smi --query-compute-apps=pid,used_memory -i 0 --format=csv,noheader,nounits | "
                "while IFS=', ' read -r pid mb; do tr '\\0' '\\n' < /proc/$pid/environ 2>/dev/null | "
                "grep -qx LABD_TASK=1 && echo \"labd $mb\"; done; true\n", timeout=5)
            if done.returncode:
                return 0.0
            mb = [float(parts[1]) for parts in (line.split() for line in done.stdout.splitlines())
                  if len(parts) == 2 and parts[0] == "labd" and parts[1].replace(".", "", 1).isdigit()]
            return sum(mb) / 1024
        except Exception:  # noqa: BLE001 - unknown use earns no credit
            return 0.0

    def amd_free_vram(self, host, lane):
        """GiB free on a remote amdgpu card: its sysfs mem_info_vram_total minus mem_info_vram_used (bytes;
        a desktop session's own use counts). The card at the lane's PCI address must still be the lane's
        card (vendor and device ids): a card that left the host closes admission, never a wrong card."""
        path = amd_sysfs(host, lane)
        done = self.d.transports[host.name].run(
            "cat " + " ".join(shlex.quote(f"{path}/{name}") for name in AMD_SYSFS_FILES) + "\n", timeout=5)
        if done.returncode:
            raise ValueError(done.stderr.strip() or f"remote amdgpu sysfs unreadable at {path}")
        return amd_free_gib(done.stdout, lane, path)

    @staticmethod
    def game_running():
        # run-game.sh execs godot/godot4 (or Godot_v*) with --path <repo>/game.
        pattern = r"(^|/)(godot[^ /]*|Godot[^ /]*)([[:space:]]|$).*--path[ =]([^ ]*/)?game([[:space:]]|$)"
        done = subprocess.run(["pgrep", "-f", pattern], capture_output=True, text=True, timeout=3)
        if done.returncode not in (0, 1):
            raise ValueError(done.stderr.strip() or "pgrep failed")
        return done.returncode == 0

    def admission(self, task, host, usage=None):
        if not task.gpu:
            return None
        lane = gpu_lane(task.gpu)
        if lane != "5080" and not task.gpu_share:
            return None
        if host.kind != "local" and not (host.kind == "ssh" and remote_lane(lane)):
            return f"waiting: the guarded {lane} lane requires a local host"
        if host.kind == "ssh":
            watch = self.remote_kernels.get(host.name)
            if watch is None or watch.state()["state"] != "watching":
                return f"waiting for {lane} guard probes: remote kernel journal unavailable"
        # The owner's own use of a card (in_use) closes it to every task on the 5080 and on the remote
        # cards (wardian is their display PC, vesper their laptop). On the 5090 it closes it to
        # any-card tasks (any_card_refusal); a task naming the 5090 keeps the 2026-12-04 rules.
        if lane != FALLBACK_FROM:
            busy = self.in_use(host.name, lane)
            if busy:
                return f"waiting: {busy}"
        usage = usage if usage is not None else self.d.usage()[host.name]
        budget = task.vram_gb
        if task.gpu_share:
            from .hosts import gpu_waiting
            if gpu_waiting(task, host, usage):
                return self.idle_reason(task, host) or f"waiting for the GPU on {host.name} (exclusive task or shared count limit)"
            # Reserve full declared peaks, including tasks not yet allocating VRAM. Live free space
            # already excludes what those peers hold now, so that much of their peaks is not
            # charged twice (LAB-SCHED: neon-audit found it was). A shared task's declared peak is
            # its upper bound (the contract it was admitted under), so the credit is at most their sum.
            # An idle exclusive holder that shared tasks joined counts its declared peak, or the
            # default budget when it declared none.
            peaks = sum(t.vram_gb or self.default_vram() for t, _ in usage.gpu_tasks if gpu_lane(t.gpu) == lane)
            # Read with the in-use probe's switch (LABD_GPU_IN_USE / [lab] gpu_in_use): off, no credit.
            if peaks > 0 and self.in_use_enabled():
                budget -= min(self.labd_vram(host, lane), peaks)
            budget += peaks
        try:
            if lane == "5080" and not host.display_shared and self.game_running():
                return "waiting for the Godot app to exit (5080 display GPU)"
            free = self.host_free_vram(host, lane)
            if free - budget < 3:
                self.vram_short[(host.name, lane)] = budget + 3 - free
                return f"waiting for {lane} VRAM: {free:.2f} GiB free; {budget:g} GiB budget + 3 GiB reserve"
        except (OSError, ValueError, subprocess.TimeoutExpired) as error:
            return f"waiting for {lane} guard probes: {error}"
        return None

    def allow_5080(self):
        """The 5080 is open to agents' GPU work only while the allow marker exists (Wrysk plays on it),
        or while Wrysk is away from the desktop (desktop_idle)."""
        return Path(str(self.d.inv.get("gpu_5080_allow_file", ALLOW_5080))).expanduser().exists() \
            or self.desktop_idle()

    def desktop_idle(self):
        """Is Wrysk away from the desktop: hypridle's idle file exists (DESKTOP_IDLE) and hypridle runs,
        so a file a crashed hypridle left behind never opens the card."""
        now = self.d.clock()
        cached = getattr(self, "idle_read", None)
        if cached and now - cached[0] < 5:
            return cached[1]
        self.idle_read = (now, self.read_desktop_idle())
        return self.idle_read[1]

    def read_desktop_idle(self):
        raw = str(self.d.inv.get("desktop_idle_file", DESKTOP_IDLE))
        runtime = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
        if not Path(raw.replace("$XDG_RUNTIME_DIR", runtime)).expanduser().exists():
            return False
        for comm in Path("/proc").glob("[0-9]*/comm"):
            try:
                if comm.read_text().strip() == "hypridle":
                    return True
            except OSError:
                continue
        return False

    def fallback_hosts(self, host, lane):
        """Where `lane` is for a task the 5090 on `host` refused: the 5080 only on that same local host,
        a remote lane on any up ssh host that lists it."""
        if lane == "5080":
            return [host] if host.kind == "local" and lane in host.gpu_names else []
        return [h for h in self.d.hosts() if h.kind == "ssh" and h.up and h.enabled and lane in h.gpu_names]

    def fallback(self, task, host, usage, refusal, job_spec=None, room=None, owner=None):
        """May a shared 5090 task the 5090 on `host` just refused (`refusal`, from `admission`) start on
        another lane (FALLBACK_LANES, module docstring)? `usage`: every host's usage; `room(task, host)`:
        does it fit that host's threads and memory now; `owner`: "job/name", for how long the 5090 has
        refused it. Returns (moved task, its host, note): a note without a task says why no lane took
        it; (None, None, None) when the rule does not apply."""
        now = self.d.clock()
        anywhere = any_card(task, job_spec)
        vram_refusal = (refusal or "").startswith(f"waiting for {FALLBACK_FROM} VRAM:")
        if not refusal or not may_move(task, job_spec) or not (anywhere or vram_refusal):
            self.refused_since.pop(owner, None)
            return None, None, None
        # (first, last) refusal: a refusal streak broken for over a minute (it was admitted, or labd
        # was not asking) starts again.
        first, last = self.refused_since.get(owner, (now, now))
        since = first if now - last <= 60 else now
        self.refused_since[owner] = (since, now)
        if len(self.refused_since) > 1000:
            self.refused_since = {k: v for k, v in self.refused_since.items() if now - v[1] <= 3600}
        holder = self.d.evictions.holder(host.name, FALLBACK_FROM,
                                         self.vram_short.get((host.name, FALLBACK_FROM), 0))
        # A remote lane costs an upload and a slower card. A task naming the 5090 waits until the 5090
        # has refused it for gpu_fallback_remote_after_s (the 2026-12-04 rule). An any-card task waits
        # only while an IDLE holder (ComfyUI keeping memory, not computing) is being asked to release,
        # for gpu_any_card_remote_after_s; a 5090 in use, held by labd's own work or short of memory
        # for any other reason sends it on at once.
        if anywhere:
            idle_holder = vram_refusal and holder and " holds " in holder and not self.in_use(host.name, FALLBACK_FROM)
            remote_after = float(self.d.inv.get("gpu_any_card_remote_after_s", ANY_CARD_REMOTE_AFTER_S)) \
                if idle_holder else 0.0
        else:
            remote_after = float(self.d.inv.get("gpu_fallback_remote_after_s", REMOTE_AFTER_S))
        if vram_refusal:
            why = f"{holder} on the {FALLBACK_FROM}" if holder else \
                f"the {FALLBACK_FROM} lacks the VRAM ({refusal.split(':', 1)[1].strip()})"
        else:
            why = f"the {FALLBACK_FROM}: " + refusal.removeprefix("waiting: ").removeprefix("waiting for ")
        budget = task.vram_gb or float(self.d.inv.get("gpu_default_vram_gb", DEFAULT_VRAM_GB))
        notes = []
        for lane in FALLBACK_LANES:
            if budget + 3 > LANE_VRAM_GB[lane]:
                notes.append(f"{lane}: {budget:g} GiB + 3 GiB reserve exceeds its {LANE_VRAM_GB[lane]} GB")
                continue
            if remote_lane(lane) and now - since < remote_after:
                notes.append(f"{lane}: tried after the {FALLBACK_FROM} refuses for {remote_after:g} s")
                continue
            targets = self.fallback_hosts(host, lane)
            if not targets and anywhere:
                notes.append(f"{lane}: no host with it is up")
            for target in targets:
                moved = moved_task(task, why, lane, budget, display_shared=target.display_shared)
                if not could_ever_fit(moved, target):
                    if anywhere:   # local files, a host pin, too big for the host: never there
                        notes.append(f"{lane}: {never_there(moved, target)}")
                    continue
                if lane == "5080":
                    if not self.allow_5080():
                        notes.append("5080: closed to agents (no allow-5080 marker)")
                        continue
                    if not moved.gpu_share and any(gpu_lane(t.gpu) == lane for t, _ in usage[target.name].gpu_tasks):
                        notes.append("5080: its lane is busy")
                        continue
                reason = self.admission(moved, target, usage[target.name])
                if reason:
                    notes.append(f"{lane}: {reason}")
                    continue
                if room is not None and not room(moved, target):
                    notes.append(f"{lane}: no room on {target.name} now")
                    continue
                self.refused_since.pop(owner, None)
                return moved, target, None
        return None, None, ("not moved: " + "; ".join(notes)) if notes else None

    def watchdog(self):
        now = self.d.clock()
        if self.last_vram is not None and now - self.last_vram < 2:
            return
        self.last_vram = now
        rows = [r for r in self.d.store.q("SELECT * FROM tasks WHERE state='running'")
                if (gpu_lane(json.loads(r["spec"]).get("gpu")) == "5080"
                    or json.loads(r["spec"]).get("gpu_share", False))
                and getattr(self.d.host(r["host"]), "kind", None) in ("local", "ssh")]
        lanes = {(r["host"], gpu_lane(json.loads(r["spec"]).get("gpu"))) for r in rows}
        for host_name, lane in sorted(lanes):
            key = (host_name, lane)
            try:
                free = self.host_free_vram(self.d.host(host_name), lane)
                self.sample_misses.pop(key, None)
                if free >= 1.5:
                    continue
                reason = f"{lane} VRAM watchdog: {free:.2f} GiB free, below 1.5 GiB safety floor"
            except (OSError, ValueError, subprocess.TimeoutExpired) as error:
                # A remote card is sampled over ssh, and a host's `.local` name fails to resolve
                # now and then (2026-12-05: one missed lookup killed a 40-minute render run on
                # vesper). A missed sample is not a fault: only a card that stays unreadable for
                # SAMPLE_MISS_S stops its tasks. The desktop's own cards keep the strict rule.
                first = self.sample_misses.setdefault(key, time.time())
                remote = getattr(self.d.host(host_name), "kind", None) == "ssh"
                if remote and time.time() - first < SAMPLE_MISS_S:
                    continue
                reason = f"{lane} VRAM watchdog: cannot sample free VRAM: {error}"
            self.stop_gpu_tasks(self.lane_key(host_name, lane),
                                dict(source="watchdog", line=reason), reason=reason)

    # ---- loop
    def tick(self):
        self.remote_tick()
        local = [h for h in self.d.hosts() if h.kind == "local" and h.gpu_slots > 0]
        idle = any("5080" in h.gpu_names for h in local) and self.desktop_idle()
        for host in local:
            if host.display_shared != idle:
                host.display_shared = idle
                self.d.log(f"desktop {'idle: the 5080 is open and shared' if idle else 'in use again: the 5080 back on its own rules'}")
                self.d.events.emit("desktop-idle" if idle else "desktop-active", host=host.name)
        if local:
            for line in self.kernel.poll(self.d.clock()):
                if XID.search(line):
                    for host in local:
                        pci = re.search(r"PCI:([0-9a-fA-F:.]+)", line)
                        bus = pci.group(1).lower() if pci else None
                        lanes = [name for name, address in host.gpu_pci_buses.items()
                                 if bus and address.lower().removesuffix(".0") == bus.removesuffix(".0")]
                        # An unidentified fault closes all lanes; known faults stay on their device.
                        for lane in lanes or host.gpu_names:
                            self.trip(self.lane_key(host.name, lane), "kernel", line)
        state = self.kernel.state() if local else dict(state="off", source=None, error="no local GPU host")
        if state != self.reported:
            self.reported = state
            self.d.store.kv_set(WATCH_KEY, dict(state, at=self.d.clock()))
            if state["state"] == "unavailable":
                self.d.events.emit("gpu-watch-unavailable", reason=state["error"])
                self.d.log(f"gpu watch: kernel log unavailable: {state['error']}")
            elif state["state"] == "watching":
                self.d.events.emit("gpu-watch", source=state["source"])
        self.watchdog()
        self.scan_logs()
        self.idle_tick()
        self.in_use_tick()

    def launched(self, job_id, name, spec, out):
        """A local GPU task just started: scan its logs from here (taskwrap appends across attempts)."""
        offsets = {}
        for path in self.log_paths(spec, out):
            try:
                offsets[str(path)] = path.stat().st_size
            except OSError:
                offsets[str(path)] = 0
        self.offsets[f"{job_id}/{name}"] = offsets
        self.d.store.kv_set(SCAN_KEY, self.offsets)

    @staticmethod
    def log_paths(spec, out):
        """The task's stdout and stderr (launch.json) and the *.log files at the top of its outputs."""
        paths = [Path(spec[k]) for k in ("stdout", "stderr") if spec.get(k)]
        out = Path(out)
        if out.is_dir():
            paths += sorted(p for p in out.glob("*.log") if p not in paths)
        return paths

    def scan_logs(self):
        rows = [r for r in self.d.store.q("SELECT t.*, j.out AS job_out FROM tasks t JOIN jobs j ON t.job=j.id "
                                          "WHERE t.state='running'")
                if self.is_gpu(r) and getattr(self.d.host(r["host"]), "kind", None) == "local"]
        live = {f"{r['job']}/{r['name']}" for r in rows}
        changed = False
        for key in [k for k in self.offsets if k not in live]:
            del self.offsets[key]
            changed = True
        tripped = set()
        for row in rows:
            lane_key = self.lane_key(row["host"], gpu_lane(json.loads(row["spec"]).get("gpu")))
            if lane_key in tripped:
                continue   # its GPU tasks were just stopped
            key = f"{row['job']}/{row['name']}"
            try:
                spec = json.loads(Path(self.d.lab_dir(row), "launch.json").read_text())
                outputs = json.loads(row["spec"]).get("outputs")
            except (OSError, ValueError):
                continue
            out = Path(outputs) if outputs else Path(row["job_out"]) / row["name"]
            fresh = key not in self.offsets   # no launch record: started before this labd knew it
            known = self.offsets.setdefault(key, {})
            changed |= fresh
            for path in self.log_paths(spec, out):
                try:
                    size = path.stat().st_size
                except OSError:
                    continue
                if str(path) not in known:
                    known[str(path)] = size if fresh else 0   # a log that appeared since launch: all of it
                    changed = True
                offset = known[str(path)]
                if size < offset:
                    offset = 0       # truncated or replaced
                if size == offset:
                    continue
                if size - offset > 4 * SCAN_CHUNK:
                    offset = size - SCAN_CHUNK   # far behind a flood of output: its newest part
                with path.open("rb") as stream:
                    stream.seek(offset)
                    data = stream.read(SCAN_CHUNK)
                end = data.rfind(b"\n") + 1
                if not end:
                    continue
                known[str(path)] = offset + end
                changed = True
                hit = next((line for line in data[:end].decode(errors="replace").splitlines()
                            if DEVICE_LOST.search(line)), None)
                if hit is not None:
                    self.trip(lane_key, f"{key} {path.name}", hit, job=row["job"], task=row["name"])
                    tripped.add(lane_key)
                    break
        if changed:
            self.d.store.kv_set(SCAN_KEY, self.offsets)

    @staticmethod
    def is_gpu(row):
        try:
            return bool(json.loads(row["spec"]).get("gpu"))
        except (TypeError, ValueError):
            return False

    # ---- the fault
    def trip(self, host_name, source, line, job=None, task=None):
        """A GPU fault on lane key `host_name`: recorded, nothing stopped or held (module docstring)."""
        now = self.d.clock()
        line = line.strip()[:500]
        faults = self.d.store.kv_get(FAULTS_KEY, [])
        last = faults[-1] if faults else None
        if last and last["lane"] == host_name and last["source"] == source \
                and now - last.get("last_at", last["at"]) < 60:
            # The same fault repeating every few seconds (Xid 109 floods): counted, not a new note.
            last.update(repeats=last.get("repeats", 0) + 1, last_at=now, last_line=line)
            self.d.store.kv_set(FAULTS_KEY, faults)
            return
        faults.append(dict(at=now, lane=host_name, source=source, line=line, job=job, task=task))
        self.d.store.kv_set(FAULTS_KEY, faults[-FAULT_NOTES:])
        self.d.events.emit("gpu-fault", host=host_name, source=source, line=line, job=job, task=task,
                           held=False)
        self.d.log(f"GPU fault on {host_name} ({source}): {line}; recorded only (faults hold nothing)")

    def stop_gpu_tasks(self, host_name, hold, reason=None):
        from .preempt import frozen_info
        physical_host = next((host.name for host in self.d.hosts()
                              if any(self.lane_key(host.name, lane) == host_name for lane in host.gpu_names)),
                             host_name)
        rows = [r for r in self.d.store.q("SELECT * FROM tasks WHERE state='running' AND host=?", physical_host)
                if self.is_gpu(r) and self.lane_key(physical_host, gpu_lane(json.loads(r["spec"]).get("gpu"))) == host_name]
        if not rows:
            return []
        launcher = self.d.launchers.get(physical_host)
        grace = float(self.d.inv.get("gpu_stop_grace_s", 10))
        entries = [(r["unit"], self.d.lab_dir(r)) for r in rows]
        failure = None
        try:
            if hasattr(launcher, "kill"):
                launcher.kill(entries, grace)
            elif launcher is not None:
                for unit, lab_dir in entries:
                    launcher.stop(unit, lab_dir)
        except Exception as error:  # noqa: BLE001
            failure = str(error)
        reason = reason or f"stopped: GPU fault on {host_name} ({hold['source']}: {hold['line'][:160]})"
        if failure:
            reason += f"; stop failed: {failure}"
            for row in rows:
                self.d.store.update("tasks", dict(job=row["job"], name=row["name"]), reason=reason)
            self.d.log(reason)  # retain occupancy until a later successful kill/poll
            return []
        stopped, ended = [], []
        for row in rows:
            # A VRAM watchdog stop outside a timing job goes back to pending and its job runs on
            # (LAB-REQUEUE, Daemon.watchdog_requeue); any other stop, or one past [lab]
            # watchdog_requeues, fails the task as before.
            requeued = self.d.watchdog_requeue(row, reason)
            if requeued is None:
                self.d.store.update("tasks", dict(job=row["job"], name=row["name"]), state="failed",
                                    reason=reason, finished=self.d.clock())
                self.d.history.close(row["job"], row["name"], "failed", reason, state="failed")
                ended.append(row)
            if frozen_info(row):
                self.d.events.emit("task-thawed", job=row["job"], task=row["name"], host=host_name,
                                   reason=f"stopped while frozen: {reason}")
            self.d.events.emit("gpu-task-stopped", job=row["job"], task=row["name"], host=host_name, reason=reason)
            if requeued is not None:
                self.d.events.emit("requeued", job=row["job"], task=row["name"], host=row["host"], **requeued)
            stopped.append(f"{row['job']}/{row['name']}")
        for row in ended:
            try:
                self.d.after_task(row["job"], row["name"])
            except Exception as error:  # noqa: BLE001
                self.d.log(f"after GPU stop {row['job']}/{row['name']}: {error}")
        return stopped

    def resume(self, host_name=None):
        """`lab gpu resume [HOST]`: faults hold nothing now; drops any hold an older labd left (a no-op
        when there is none, never an error)."""
        if host_name and host_name.endswith("-5090"):
            host_name = host_name.removesuffix("-5090")
        holds = self.holds()
        for name in [n for n in ([host_name] if host_name else list(holds)) if n in holds]:
            hold = holds.pop(name)
            self.d.events.emit("gpu-resumed", host=name, held_s=round(self.d.clock() - hold["at"], 1),
                               reason=hold.get("line"))
        self.d.store.kv_set(HOLD_KEY, holds)

    def close(self):
        self.kernel.close()
        for watch in self.remote_kernels.values():
            watch.close()
