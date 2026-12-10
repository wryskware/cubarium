"""Transports (local, ssh) and launchers (systemd transient units, setsid fallback).

Every task runs taskwrap.py. Locally that is its own transient unit:
  systemd-run --user --collect --unit=lab-<job>-<task> ... taskwrap.py launch.json
so restarting labd never kills a task and an OOM stays inside that unit. The setsid
launcher exists only for hosts where user units would not survive (eidolon has
Linger=no, so its user manager stops with the last session) and for hermetic tests.
"""

import json
import shlex
import subprocess


class LocalTransport:
    remote = False

    def run(self, script, timeout=60):
        return subprocess.run(["bash", "-s"], input=script, capture_output=True, text=True, timeout=timeout)

    def put(self, local, remote, timeout=600):
        if str(local) == str(remote):
            return
        subprocess.run(["mkdir", "-p", str(remote).rsplit("/", 1)[0]], check=True)
        subprocess.run(["cp", "-a", "--reflink=auto", str(local), str(remote)], check=True, timeout=timeout)

    def get(self, remote, local, timeout=600, exclude=(), compress=False, paths=None):
        """Copy remote/ into local/. With `exclude` or `paths` (as SshTransport.get) it copies
        through rsync and returns the bytes moved; the plain copy returns None."""
        if str(local) == str(remote):
            return 0
        subprocess.run(["mkdir", "-p", str(local)], check=True)
        if not exclude and paths is None and not compress:
            subprocess.run(["cp", "-a", "--reflink=auto", f"{remote}/.", str(local)], check=True, timeout=timeout)
            return None
        return rsync_get(None, f"{remote}/", f"{local}/", timeout, exclude, compress, paths, side="sent")

    def put_dir(self, local, remote, timeout=600):
        self.get(local, remote, timeout)

    def put_files(self, local, remote, files, timeout=600):
        """Copy the listed files (relative to local) under remote, keeping their relative paths."""
        if not files or str(local) == str(remote):
            return
        subprocess.run(["mkdir", "-p", str(remote)], check=True)
        subprocess.run(["cp", "-a", "--reflink=auto", "--parents", "--", *files, str(remote)], cwd=str(local),
                       check=True, timeout=timeout, capture_output=True)


class SshTransport:
    """ssh HOST 'bash -s' with the script on stdin: works under a fish login shell."""
    remote = True

    def __init__(self, address, options=()):
        self.address = address
        self.options = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", *options]

    def run(self, script, timeout=60):
        return subprocess.run(["ssh", *self.options, self.address, "bash -s"], input=script,
                              capture_output=True, text=True, timeout=timeout)

    def _rsh(self):
        return "ssh " + " ".join(shlex.quote(o) for o in self.options)

    def put(self, local, remote, timeout=600):
        self.run(f"mkdir -p {shlex.quote(str(remote).rsplit('/', 1)[0])}")
        subprocess.run(["rsync", "-a", "-e", self._rsh(), str(local), f"{self.address}:{remote}"],
                       check=True, timeout=timeout, capture_output=True)

    def get(self, remote, local, timeout=600, exclude=(), compress=False, paths=None):
        """rsync remote/ home; returns the bytes received over the wire (rsync --stats).
        `exclude`: rsync patterns left behind (e.g. "ckpt/"); `compress`: -z (rsync picks
        zstd when both ends have it); `paths`: copy only these (relative, recursively)."""
        subprocess.run(["mkdir", "-p", str(local)], check=True)
        return rsync_get(self._rsh(), f"{self.address}:{remote}/", f"{local}/", timeout, exclude, compress, paths)

    def put_dir(self, local, remote, timeout=600):
        self.run(f"mkdir -p {shlex.quote(str(remote))}")
        subprocess.run(["rsync", "-a", "-e", self._rsh(), f"{local}/", f"{self.address}:{remote}/"],
                       check=True, timeout=timeout, capture_output=True)

    def put_files(self, local, remote, files, timeout=600):
        """rsync only the listed files (relative to local); a resume never sends old checkpoints."""
        if not files:
            return
        done = self.run(f"mkdir -p {shlex.quote(str(remote))}")
        if done.returncode:
            raise RuntimeError(f"mkdir {remote}: {done.stderr.strip()[-300:]}")
        subprocess.run(["rsync", "-a", "--files-from=-", "-e", self._rsh(), f"{local}/", f"{self.address}:{remote}/"],
                       input="\n".join(files) + "\n", text=True, check=True, timeout=timeout, capture_output=True)


def rsync_get(rsh, source, target, timeout, exclude=(), compress=False, paths=None, side="received"):
    """One rsync pull with --stats; returns the bytes it received. `paths=[]` copies nothing."""
    if paths is not None and not paths:
        return 0
    command = ["rsync", "-a", "--stats", *(["-e", rsh] if rsh else []), *(["-z"] if compress else []),
               *(f"--exclude={pattern}" for pattern in exclude)]
    stdin = None
    if paths is not None:
        command += ["-r", "--files-from=-"]
        stdin = "\n".join(paths) + "\n"
    done = subprocess.run([*command, source, target], input=stdin, text=True, check=True, timeout=timeout,
                          capture_output=True)
    from .transfer import rsync_received
    return rsync_received(done.stdout, side)


def write_file(transport, path, text):
    if not transport.remote:
        from .store import atomic_write
        atomic_write(path, text)
        return
    q = shlex.quote(str(path))
    done = transport.run(f"mkdir -p \"$(dirname {q})\" && cat > {q}.tmp <<'LABD_EOF'\n{text}\nLABD_EOF\nmv {q}.tmp {q}\n")
    if done.returncode:
        raise RuntimeError(f"cannot write {path}: {done.stderr.strip()[-300:]}")


class LaunchError(RuntimeError):
    """A launcher's start script failed; returncode 255 is ssh itself (the host, not the task)."""

    def __init__(self, message, returncode):
        super().__init__(message)
        self.returncode = returncode


class PollResult(dict):
    """Launcher.poll's {unit: (rc dict or None, alive bool)}, plus `released`: {unit: raw text of
    the unit's RELEASE_FILE} for each unit whose lab dir has one (hosts.py header), `boot`: the
    host's boot id at the poll (None if unread), `pids`: {unit: pid.json dict} for each unit
    without an rc.json (its `boot_id` is the boot the task ran in), and for a running unit
    `cpu`: {unit: (CPU seconds so far, seconds since taskwrap measured them)} from its cpu.json
    (taskwrap.py CPU_FILE; the age is by the host's own clock), and `waits`: {unit: the dict
    snaprun.py wrote to its wait.json} while its wrapper waits for something (a shared target)."""

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.released = {}
        self.boot = None
        self.pids = {}
        self.cpu = {}
        self.waits = {}
        self.now = None   # the host's clock (epoch seconds) at the poll


class Launcher:
    name = "?"
    # The host's boot id, read by every poll (taskwrap.py writes the boot a task ran in).
    BOOT_ID = "cat /proc/sys/kernel/random/boot_id 2>/dev/null"

    def __init__(self, transport, python="python3"):
        self.transport = transport
        self.python = python

    def poll(self, entries):
        """entries: [(unit, lab_dir)] -> {unit: (rc dict or None, alive bool)}"""
        if not entries:
            return {}
        # Liveness first, rc.json second: taskwrap writes rc.json before it exits, so a task
        # that was dead at the check has its rc.json by the time we look. Checking rc.json
        # first raced a task ending between the two checks into a false "gone without rc.json".
        lines = [f'echo "- BOOT $({self.BOOT_ID})"',
                 'echo "- NOW $(date +%s)"',
                 "for pair in " + " ".join(shlex.quote(f"{u}|{d}") for u, d in entries) + "; do",
                 '  u=${pair%%|*}; d=${pair#*|}',
                 f"  a=$({self.alive_check('$u', '$d')})",
                 '  if [ -f "$d/gpu-failure.json" ]; then echo "$u GPUFAIL $(tr -d "\\n" < "$d/gpu-failure.json")"; continue; fi',
                 '  if [ -f "$d/rc.json" ]; then echo "$u RC $(tr -d "\\n" < "$d/rc.json")"; continue; fi',
                 '  echo "$a"',
                 '  if [ -f "$d/pid.json" ]; then echo "$u PID $(tr -d "\\n" < "$d/pid.json")"; fi',
                 # hosts.RELEASE_FILE: a running batch's given-back instances (hosts.py header)
                 '  if [ -f "$d/released.json" ]; then echo "$u REL $(tr -d "\\n" < "$d/released.json")"; fi',
                 # taskwrap.py CPU_FILE and WAIT_FILE: the task's CPU so far, what its wrapper waits for
                 '  if [ -f "$d/cpu.json" ]; then echo "$u CPU $(tr -d "\\n" < "$d/cpu.json")"; fi',
                 '  if [ -f "$d/wait.json" ]; then echo "$u WAIT $(tr -d "\\n" < "$d/wait.json")"; fi',
                 "done"]
        done = self.transport.run("\n".join(lines) + "\n", timeout=60)
        if done.returncode:
            raise RuntimeError(f"poll failed: {done.stderr.strip()[-300:]}")
        result = PollResult()
        for line in done.stdout.splitlines():
            unit, _, rest = line.partition(" ")
            word, _, payload = rest.partition(" ")
            if unit == "-" and word == "BOOT":
                result.boot = payload.strip() or None
            elif unit == "-" and word == "NOW":
                try:
                    result.now = float(payload)
                except ValueError:
                    pass
            elif word in ("CPU", "WAIT"):
                try:
                    data = json.loads(payload)
                except ValueError:
                    continue
                if not isinstance(data, dict):
                    continue
                if word == "WAIT":
                    result.waits[unit] = data
                elif isinstance(data.get("cpu_s"), (int, float)) and isinstance(data.get("at"), (int, float)):
                    result.cpu[unit] = (float(data["cpu_s"]), data["at"])
            elif word == "PID":
                try:
                    result.pids[unit] = json.loads(payload)
                except ValueError:
                    pass
            elif word == "REL":
                result.released[unit] = payload   # raw text; the daemon validates it
            elif word in ("RC", "GPUFAIL"):
                try:
                    rc = json.loads(payload)
                    if word == "GPUFAIL":
                        rc = dict(rc=1, gpu_failure=rc["reason"])
                    result[unit] = (rc, False)
                except ValueError:
                    result[unit] = (None, True)
            elif word != "UNKNOWN":
                result[unit] = (None, word == "ALIVE")
        # CPU readings as (seconds, age): the host's clock against the host's clock, so skew between
        # hosts does not matter; with no clock read they are unknown.
        result.cpu = ({unit: (cpu_s, max(0.0, result.now - at)) for unit, (cpu_s, at) in result.cpu.items()}
                      if result.now is not None else {})
        return result


class SystemdLauncher(Launcher):
    name = "systemd"

    def start(self, unit, launch_path, lab_dir, cwd, mem_gb=None, timeout_h=None, taskwrap=None):
        props = [f"--property=WorkingDirectory={cwd}"]
        if mem_gb:
            props.append(f"--property=MemoryMax={int(mem_gb * 1024)}M")
        if timeout_h:
            props.append(f"--property=RuntimeMaxSec={int(timeout_h * 3600)}")
        argv = ["systemd-run", "--user", "--collect", "--quiet", f"--unit={unit}", *props,
                self.python, str(taskwrap), str(launch_path)]
        done = self.transport.run(shlex.join(argv) + "\n", timeout=30)
        if done.returncode:
            raise LaunchError(f"systemd-run failed: {done.stderr.strip()[-400:]}", done.returncode)

    def alive_check(self, unit, lab_dir):
        return (f'state=$(systemctl --user is-active "{unit}.service" 2>/dev/null); '
                f'case "$state" in active|activating|deactivating|reloading) echo "{unit} ALIVE";; '
                f'*) echo "{unit} DEAD";; esac')

    def stop(self, unit, lab_dir):
        # systemd refuses to stop a frozen unit ("Cannot perform operation on frozen unit"), so thaw first.
        q = shlex.quote(unit)
        self.transport.run(f"systemctl --user thaw {q}.service 2>/dev/null; "
                           f"systemctl --user stop {q}.service 2>/dev/null; "
                           f"systemctl --user reset-failed {q}.service 2>/dev/null; true\n")

    def kill(self, entries, grace_s=10):
        """Stop now (a GPU fault, labkit/gpuguard.py): thaw, SIGTERM every process of each unit, wait up
        to `grace_s` for them all to go, then SIGKILL what is left. Never `systemctl stop`, which waits
        the unit's whole TimeoutStopSec."""
        if not entries:
            return
        units = " ".join(shlex.quote(f"{unit}.service") for unit, _ in entries)
        tries = max(1, int(float(grace_s) / 0.5))
        self.transport.run(
            f'for u in {units}; do systemctl --user thaw "$u" 2>/dev/null; '
            f'systemctl --user kill --signal=SIGTERM "$u" 2>/dev/null; done; '
            f'for i in $(seq {tries}); do alive=0; for u in {units}; do '
            f'systemctl --user is-active --quiet "$u" && alive=1; done; [ $alive = 0 ] && break; sleep 0.5; done; '
            f'for u in {units}; do systemctl --user kill --signal=SIGKILL "$u" 2>/dev/null; '
            f'systemctl --user stop --no-block "$u" 2>/dev/null; done; true\n', timeout=float(grace_s) + 30)

    def freeze(self, entries):
        """cgroup v2 freezer through systemd. entries: [(unit, lab_dir)] -> {unit: frozen now}."""
        return self._freezer(entries, "freeze")

    def thaw(self, entries):
        """-> {unit: nothing of it is frozen any more} (a unit that is gone counts as thawed)."""
        return self._freezer(entries, "thaw")

    def freezer_states(self, entries):
        """Read-only: {unit: (FreezerState, ActiveState)}, e.g. ("frozen", "active") for a unit
        frozen from outside with `systemctl --user freeze`. A unit systemd does not know is absent."""
        if not entries:
            return {}
        lines = []
        for unit, _ in entries:
            q = shlex.quote(f"{unit}.service")
            lines.append(f"s=$(systemctl --user show -p FreezerState --value {q} 2>/dev/null); "
                         f"a=$(systemctl --user show -p ActiveState --value {q} 2>/dev/null); "
                         f'echo {shlex.quote(unit)} "${{s:-none}}" "${{a:-none}}"')
        done = self.transport.run("\n".join(lines) + "\n", timeout=60)
        if done.returncode:
            raise RuntimeError(f"freezer states failed: {done.stderr.strip()[-300:]}")
        result = {}
        for line in done.stdout.splitlines():
            parts = line.split()
            if len(parts) == 3 and parts[1] != "none" and parts[2] not in ("none", "inactive"):
                result[parts[0]] = (parts[1], parts[2])
        return result

    def _freezer(self, entries, verb):
        if not entries:
            return {}
        lines = []
        for unit, _ in entries:
            q = shlex.quote(f"{unit}.service")
            lines.append(f"systemctl --user {verb} {q} >/dev/null 2>&1; "
                         f"s=$(systemctl --user show -p FreezerState --value {q} 2>/dev/null); "
                         f"a=$(systemctl --user is-active {q} 2>/dev/null); "
                         f'echo {shlex.quote(unit)} "${{s:-none}}" "${{a:-none}}"')
        done = self.transport.run("\n".join(lines) + "\n", timeout=60)
        if done.returncode:
            raise RuntimeError(f"{verb} failed: {done.stderr.strip()[-300:]}")
        result = {}
        for line in done.stdout.splitlines():
            parts = line.split()
            if len(parts) == 3:
                unit, state, active = parts
                live = active in ("active", "activating", "deactivating", "reloading")
                result[unit] = (state == "frozen" and live) if verb == "freeze" else (state != "frozen" or not live)
        return result


# Signal every process in session $c (pkill -s; a plain process-group kill where pkill is missing).
SESSION_SIGNAL = ('if command -v pkill >/dev/null 2>&1; then pkill -{sig} -s "$c" 2>/dev/null; '
                  'else kill -{sig} -- -"$c" 2>/dev/null; fi')


class SetsidLauncher(Launcher):
    """Fallback only: a session leader plus pid files, polled through /proc."""
    name = "setsid"
    # Shell tests over the process table: Linux reads /proc; DarwinLauncher reads ps.
    WRAPPER_TEST = "grep -q taskwrap /proc/$p/cmdline 2>/dev/null"        # is pid $p a taskwrap?
    CHILD_STATE = 'sed "s/.*) //" /proc/$c/stat 2>/dev/null | cut -d" " -f1'   # $c's state letter (T: stopped)
    FRESH = '-newermt "-60 seconds"'                                          # find: written in the last minute
    SESSION_SIGNAL = SESSION_SIGNAL                                             # signal session $c (below)

    def detach(self, argv):
        """The shell words that start argv in its own session, detached from this one."""
        return f"setsid -f {argv}"

    def start(self, unit, launch_path, lab_dir, cwd, mem_gb=None, timeout_h=None, taskwrap=None):
        q = shlex.quote
        script = (f"mkdir -p {q(str(lab_dir))} && cd {q(str(cwd))} && "
                  + self.detach(f"{q(self.python)} {q(str(taskwrap))} {q(str(launch_path))}") +
                  f" </dev/null >>{q(str(lab_dir))}/wrap.log 2>&1\n")
        done = self.transport.run(script, timeout=30)
        if done.returncode:
            raise LaunchError(f"{self.name} launch failed: {done.stderr.strip()[-400:]}", done.returncode)

    def alive_check(self, unit, lab_dir):
        # The wrapper writes pid.json right after starting its child; before that a fresh
        # launch may still be starting. An unknown answer keeps a normal task running and
        # an uncertain start pending; neither adoption nor relaunch is justified yet.
        return (f'p=$(sed -n \'s/.*"wrapper": \\([0-9]*\\).*/\\1/p\' "{lab_dir}/pid.json" 2>/dev/null); '
                f'if [ -n "$p" ] && {self.WRAPPER_TEST}; then echo "{unit} ALIVE"; '
                f'elif [ -z "$p" ] && [ -n "$(find "{lab_dir}" -maxdepth 1 -name launch.json {self.FRESH} 2>/dev/null)" ]; '
                f'then echo "{unit} UNKNOWN"; else echo "{unit} DEAD"; fi')

    def stop(self, unit, lab_dir):
        q = shlex.quote(str(lab_dir))
        self.transport.run(
            f'for i in $(seq 50); do [ -f {q}/pid.json ] && break; [ -f {q}/rc.json ] && break; sleep 0.1; done; '
            f'p=$(sed -n \'s/.*"wrapper": \\([0-9]*\\).*/\\1/p\' {q}/pid.json 2>/dev/null); '
            f'c=$(sed -n \'s/.*"child": \\([0-9]*\\).*/\\1/p\' {q}/pid.json 2>/dev/null); '
            # A frozen (SIGSTOPped) task only acts on SIGTERM once continued.
            f'[ -n "$c" ] && {{ {self.SESSION_SIGNAL.format(sig="CONT")}; }}; '
            '[ -n "$p" ] && kill -TERM "$p" 2>/dev/null; '
            'for i in 1 2 3 4 5 6 7 8 9 10; do [ -n "$p" ] && kill -0 "$p" 2>/dev/null || break; sleep 0.5; done; '
            '[ -n "$c" ] && kill -KILL -- -"$c" 2>/dev/null; [ -n "$p" ] && kill -KILL "$p" 2>/dev/null; true\n')


    def kill(self, entries, grace_s=10):
        """Stop now: `stop` already sends SIGTERM, waits 5 s, then SIGKILLs the session."""
        for unit, lab_dir in entries:
            self.stop(unit, lab_dir)

    def freeze(self, entries):
        """SIGSTOP the child's whole session (taskwrap starts it with start_new_session, so the
        session id is the child pid). The wrapper keeps running: it is only waiting on the child,
        and stays able to receive a stop. Cgroup freezing is not available here: a setsid task
        lives in its ssh session's root-owned scope. -> {unit: stopped now}."""
        return self._signal(entries, "STOP")

    def thaw(self, entries):
        """SIGCONT the session. -> {unit: not stopped any more} (a finished task counts as thawed)."""
        return self._signal(entries, "CONT")

    def _signal(self, entries, sig):
        if not entries:
            return {}
        stopped = '[ "$st" = T ]' if sig == "STOP" else '[ "$st" != T ]'
        lines = []
        for unit, lab_dir in entries:
            q, u = shlex.quote(str(lab_dir)), shlex.quote(unit)
            lines.append(
                f'p=$(sed -n \'s/.*"wrapper": \\([0-9]*\\).*/\\1/p\' {q}/pid.json 2>/dev/null); '
                f'c=$(sed -n \'s/.*"child": \\([0-9]*\\).*/\\1/p\' {q}/pid.json 2>/dev/null); '
                f'if [ -f {q}/rc.json ] || [ -z "$c" ] || [ -z "$p" ] || ! {self.WRAPPER_TEST}; '
                f'then echo {u} GONE; else {self.SESSION_SIGNAL.format(sig=sig)}; '
                f'for i in 1 2 3 4 5 6 7 8 9 10; do st=$({self.CHILD_STATE}); '
                f'{stopped} && break; sleep 0.05; done; echo {u} STATE "${{st:-none}}"; fi')
        done = self.transport.run("\n".join(lines) + "\n", timeout=60)
        if done.returncode:
            raise RuntimeError(f"signal {sig} failed: {done.stderr.strip()[-300:]}")
        result = {}
        for line in done.stdout.splitlines():
            parts = line.split()
            if len(parts) >= 2:
                unit, word, state = parts[0], parts[1], (parts[2] if len(parts) > 2 else "none")
                if word == "GONE":
                    result[unit] = sig == "CONT"
                elif word == "STATE":
                    result[unit] = (state == "T") if sig == "STOP" else (state != "T")
        return result


class DarwinLauncher(SetsidLauncher):
    """A macOS host (labkit/hostos.py): no setsid, systemd or /proc. A Python fork + setsid detaches the
    wrapper (as `setsid -f`); ps answers liveness and stop state; kern.bootsessionuuid is the boot id.
    With `caffeinate` (hosts.toml) the wrapper runs under `caffeinate -i`, which holds the laptop out of
    idle sleep until the wrapper exits; the wrapper's pid is still taskwrap's own (caffeinate execs nothing
    in between), so stop, freeze and the poll work on it unchanged. bash 3.2 safe."""
    name = "darwin"
    BOOT_ID = "sysctl -n kern.bootsessionuuid 2>/dev/null"
    WRAPPER_TEST = "ps -p $p -o command= 2>/dev/null | grep -q taskwrap"
    CHILD_STATE = "ps -o state= -p $c 2>/dev/null | cut -c1"
    FRESH = "-mtime -60s"     # BSD find: modified less than 60 s ago
    # macOS pkill has no -s: signal the process group (taskwrap starts the child as its own session
    # and group leader, so the group is the session unless a descendant made its own).
    SESSION_SIGNAL = 'kill -{sig} -- -"$c" 2>/dev/null'
    DETACH = "import os, sys\nif os.fork(): os._exit(0)\nos.setsid()\nos.execvp(sys.argv[1], sys.argv[1:])"

    def __init__(self, transport, python="python3", caffeinate=False):
        super().__init__(transport, python)
        self.caffeinate = caffeinate

    def detach(self, argv):
        awake = "caffeinate -i " if self.caffeinate else ""
        return f"{shlex.quote(self.python)} -c {shlex.quote(self.DETACH)} {awake}{argv}"


LAUNCHERS = {"systemd": SystemdLauncher, "setsid": SetsidLauncher, "darwin": DarwinLauncher}


def systemd_user_works(transport):
    """User units work and survive the session only with a running manager and linger
    (or locally, where the desktop session keeps the manager alive)."""
    script = ('systemctl --user show-environment >/dev/null 2>&1 && echo manager-ok; '
              'loginctl show-user "$USER" -p Linger 2>/dev/null; true\n')
    done = transport.run(script, timeout=20)
    if done.returncode:
        return False, done.stderr.strip()
    out = done.stdout
    manager = "manager-ok" in out
    linger = "Linger=yes" in out
    return manager and (linger or not transport.remote), out.strip()
