"""Cargo off the desktop runs labd's own rust at the desktop's version (labkit/toolchain.py).

Fakes only, never a real remote: the wrapper and the bootstrap script run under bash in a sandbox
HOME with fake curl / rustup / rustc, and placement runs on test_fair's daemon harness. The
expected versions come from explicit inputs or toolchain.local_toolchain(), never pinned numbers.
"""

import contextlib
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import test_fair
from labkit import cli, toolchain
from labkit.core import Context, Task
from labkit.daemon import parse_probe
from labkit.hosts import could_ever_fit, launch_argv
from labkit.kinds.build import Build
from labkit.kinds.cargo_test import CargoTest
from labkit.store import Paths

TRIPLE = "x86_64-unknown-linux-gnu"


def sandbox_dir(test):
    temp = tempfile.TemporaryDirectory(prefix=".toolchain-test-", dir=Path(__file__).resolve().parents[3])
    test.addCleanup(temp.cleanup)
    return Path(temp.name)


def snapshot(base, skip):
    """{path: sha256} of every file under base, except paths under `skip`."""
    found = {}
    for path in base.rglob("*"):
        if path.is_file() and not any(path.is_relative_to(s) for s in skip):
            found[path] = hashlib.sha256(path.read_bytes()).hexdigest()
    return found


class WrapperTests(unittest.TestCase):
    def setUp(self):
        self.base = sandbox_dir(self)
        self.root = self.base / "lab"
        self.paths = Paths(self.base / "state", self.base / "cache", self.base / "runs", self.base / "hosts.toml")

    def remote_argv(self, command=("cargo", "nextest", "run", "--workspace")):
        spec = dict(repo=str(self.base), commit="c" * 40, dirty=False, pinned=True, command=list(command))
        ctx = Context(self.paths)
        CargoTest().validate(spec, ctx)
        (task,) = CargoTest().plan(SimpleNamespace(spec=spec), ctx)
        # What the daemon launches on a remote host whose lab root is self.root.
        task.remote_argv = launch_argv(task, SimpleNamespace(kind="ssh", root=str(self.root)), task.remote_argv)
        return task

    def run_wrapper(self, remote):
        """The launched remote argv, its command swapped for `env`."""
        script = remote[2]
        return subprocess.run(["bash", "-c", script, remote[3], "env"], capture_output=True, text=True,
                              timeout=30, env=dict(PATH="/usr/bin:/bin", HOME=str(self.base / "home")))

    def install_fake_toolchain(self, version):
        (self.root / "rustup/toolchains" / f"{version}-{TRIPLE}").mkdir(parents=True)
        (self.root / "cargo/bin").mkdir(parents=True, exist_ok=True)
        cargo = self.root / "cargo/bin/cargo"
        cargo.write_text("#!/bin/sh\necho fake cargo\n")
        cargo.chmod(0o755)

    def test_cargo_test_remote_argv_sets_both_homes_under_root_and_the_local_toolchain(self):
        task = self.remote_argv()
        remote = task.remote_argv
        self.assertEqual(remote[:2], ["bash", "-c"])
        # The command itself rides through untouched after the wrapper.
        self.assertEqual(remote[-4:], ["cargo", "nextest", "run", "--workspace"])
        self.install_fake_toolchain(toolchain.local_toolchain())
        done = self.run_wrapper(remote)
        self.assertEqual(done.returncode, 0, done.stderr)
        env = dict(line.split("=", 1) for line in done.stdout.splitlines() if "=" in line)
        self.assertEqual(Path(env["RUSTUP_HOME"]), self.root / "rustup")
        self.assertEqual(Path(env["CARGO_HOME"]), self.root / "cargo")
        self.assertEqual(env["RUSTUP_TOOLCHAIN"], toolchain.local_toolchain())
        self.assertEqual(Path(env["PATH"].split(":")[0]), self.root / "cargo/bin")
        # The local argv (desktop) keeps the desktop's own cargo: no wrapper there.
        self.assertNotIn("RUSTUP_TOOLCHAIN", " ".join(task.argv))

    def test_wrapper_refuses_to_run_when_the_toolchain_is_missing_or_another_version(self):
        task = self.remote_argv(("cargo", "test"))
        for installed in (None, "0.0.1"):
            with self.subTest(installed=installed):
                if installed:
                    self.install_fake_toolchain(installed)
                done = self.run_wrapper(task.remote_argv)
                self.assertEqual(done.returncode, toolchain.TOOLCHAIN_MISSING_RC)
                self.assertNotIn("RUSTUP_HOME=", done.stdout)   # `env` never ran
                self.assertIn("lab bootstrap", done.stderr)

    def test_ec2_build_uses_the_same_wrapper_and_installs_its_own(self):
        spec = dict(repo=str(self.base), commit="c" * 40, dirty=False, pinned=True, arch="aarch64",
                    target="voxel_census", toolchain="1.2.3")
        ctx = Context(self.paths)
        ctx.arch = "x86_64"
        ctx.binary = lambda *a, **k: "binary:key"
        ctx.artifact = lambda key: None
        Build().validate(spec, ctx)
        (task,) = Build().plan(SimpleNamespace(spec=spec, state={}), ctx)
        self.assertEqual(task.argv[:3], ["bash", "-c", toolchain.env_script("1.2.3")])
        self.assertIn("rustup toolchain install 1.2.3", task.argv[2])
        self.assertEqual(task.meta["toolchain"], "self")
        # It brings its own toolchain, so it asks none of the host.
        from labkit.hosts import task_toolchain, task_tools
        self.assertIsNone(task_toolchain(task))
        self.assertFalse(any(t.startswith(toolchain.RUST_PREFIX) for t in task_tools(task)))


class BootstrapScriptTests(unittest.TestCase):
    """bootstrap_script under bash with fake curl / rustup: what it writes and what it re-does."""

    FAKE_RUSTUP = """#!/bin/bash
echo "rustup $*" >> "$CALLS"
case "$1" in
  --version) echo "rustup 9.9.9 (fake)" ;;
  toolchain) mkdir -p "$RUSTUP_HOME/toolchains/$3-x86_64-unknown-linux-gnu" ;;
esac
"""
    FAKE_RUSTC = '#!/bin/bash\necho "rustc ${1#+} (fake)"\n'
    INSTALLER = """echo "installer $* tmp=$(mktemp -d)" >> "$CALLS"
mkdir -p "$CARGO_HOME/bin" "$RUSTUP_HOME"
cp "$FAKES/rustup" "$CARGO_HOME/bin/rustup"
cp "$FAKES/rustc" "$CARGO_HOME/bin/rustc"
cp "$FAKES/rustc" "$CARGO_HOME/bin/cargo"
echo 'export PATH="$CARGO_HOME/bin:$PATH"' > "$CARGO_HOME/env"
"""

    def setUp(self):
        self.base = sandbox_dir(self)
        self.home = self.base / "home"
        (self.home / ".config/fish").mkdir(parents=True)
        for name in (".bashrc", ".profile", ".bash_profile", ".config/fish/config.fish"):
            (self.home / name).write_text(f"# {name}\n")
        self.fakes = self.base / "fakes"
        self.fakes.mkdir()
        self.calls = self.base / "calls.log"
        for name, text in (("rustup", self.FAKE_RUSTUP), ("rustc", self.FAKE_RUSTC),
                           ("installer.sh", self.INSTALLER)):
            (self.fakes / name).write_text(text)
            (self.fakes / name).chmod(0o755)
        bin_dir = self.base / "bin"
        bin_dir.mkdir()
        (bin_dir / "curl").write_text(f'#!/bin/bash\necho "curl $*" >> "$CALLS"\n'
                                      f'case "$*" in *sh.rustup.rs*) cat "{self.fakes}/installer.sh" ;; *) exit 22 ;; esac\n')
        (bin_dir / "curl").chmod(0o755)
        self.env = dict(HOME=str(self.home), PATH=f"{bin_dir}:/usr/bin:/bin", CALLS=str(self.calls),
                        FAKES=str(self.fakes))
        self.root = self.home / "cubarium-train/lab"

    def bootstrap(self, version="1.2.3"):
        return subprocess.run(["bash", "-s"], input=toolchain.bootstrap_script("~/cubarium-train/lab", version),
                              capture_output=True, text=True, timeout=60, env=self.env)

    def test_installs_once_under_root_only_and_is_idempotent(self):
        before = snapshot(self.base, [self.calls, self.root])
        first = self.bootstrap()
        self.assertEqual(first.returncode, 0, first.stdout + first.stderr)
        calls = self.calls.read_text().splitlines()
        installers = [c for c in calls if c.startswith("installer")]
        self.assertEqual(len(installers), 1, calls)
        self.assertIn("--no-modify-path", installers[0])
        self.assertIn("-y", installers[0].split())
        # The installer's scratch is under root, not /tmp.
        self.assertTrue(installers[0].split("tmp=")[1].startswith(str(self.root / "tmp")), installers[0])
        self.assertEqual([c for c in calls if c.startswith("rustup toolchain install")],
                         ["rustup toolchain install 1.2.3 --profile minimal"])
        self.assertTrue((self.root / "rustup/toolchains" / f"1.2.3-{TRIPLE}").is_dir())
        self.assertIn("rust 1.2.3: installing", (self.root / "logs/bootstrap.log").read_text())
        # Nothing outside root changed: shell profiles and everything else are as they were.
        self.assertEqual(snapshot(self.base, [self.calls, self.root]), before)

        second = self.bootstrap()
        self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
        self.assertEqual(self.calls.read_text().splitlines()[len(calls):], ["rustup --version"])
        self.assertIn("rustup: present", second.stdout)
        self.assertIn("rust 1.2.3: present", second.stdout)
        self.assertEqual(snapshot(self.base, [self.calls, self.root]), before)

    def test_a_new_desktop_version_adds_a_toolchain_beside_the_old(self):
        self.assertEqual(self.bootstrap("1.2.3").returncode, 0)
        done = self.bootstrap("1.2.4")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(sum(c.startswith("installer") for c in self.calls.read_text().splitlines()), 1)
        info = parse_probe(subprocess.run(["bash", "-s"], input=toolchain.probe_lines("~/cubarium-train/lab"),
                                          capture_output=True, text=True, timeout=30, env=self.env).stdout)
        # The probe also reports this machine's own Godot when it has one (toolchain.GODOT_TOOL): not
        # what this test is about.
        self.assertEqual(set(toolchain.probe_tools(info)) - {toolchain.GODOT_TOOL}, {"rust-1.2.3", "rust-1.2.4"})


class BootstrapCommandTests(unittest.TestCase):
    def setUp(self):
        self.base = sandbox_dir(self)
        self.paths = Paths(self.base / "state", self.base / "cache", self.base / "runs", self.base / "hosts.toml")
        self.paths.hosts.write_text(
            '[hosts.desktop]\nkind = "local"\ncpus = 8\n'
            '[hosts.cloud]\nkind = "ec2"\ncpus = 8\nroot = "/srv/lab"\n'
            '[hosts.far]\nkind = "ssh"\naddress = "far.invalid"\ncpus = 8\nroot = "~/lab"\n')
        self.runs = []

    def bootstrap(self, host):
        transport = SimpleNamespace(run=lambda script, timeout=60: self.runs.append(script)
                                    or SimpleNamespace(returncode=0, stdout="ok\n", stderr=""))
        args = SimpleNamespace(host=host, toolchain="1.2.3", timeout=10, print=False)
        with contextlib.redirect_stdout(io.StringIO()):
            return cli.cmd_bootstrap(args, self.paths, transport=transport)

    def test_refused_for_local_and_ec2_hosts(self):
        for host in ("desktop", "cloud", "ec2"):
            with self.subTest(host=host):
                with self.assertRaises(ValueError):
                    self.bootstrap(host)
        self.assertEqual(self.runs, [])

    def test_ssh_host_runs_the_bootstrap_script_for_its_root(self):
        self.assertEqual(self.bootstrap("far"), 0)
        self.assertEqual(self.runs, [toolchain.bootstrap_script("~/lab", "1.2.3")])


class PlacementTests(unittest.TestCase):
    setUp = test_fair.FairTests.setUp
    launch = test_fair.FairTests.launch
    task = test_fair.FairTests.task

    def far(self):
        from dataclasses import replace
        desktop = self.d.inv.hosts["desktop"]
        desktop.tools = ["nextest"]
        far = self.d.inv.hosts["far"] = replace(desktop, name="far", kind="ssh", tools=[], gpu_lanes=[],
                                                root=str(self.paths.state / "far"))
        return far

    def probe(self, far, text):
        self.d.apply_probe(far, parse_probe(text))

    def insert(self, job, task, submitted=1, kind="cargo-test"):
        self.d.store.x("INSERT OR IGNORE INTO jobs(id,kind,state,spec,out,priority,submitted) VALUES(?,?,?,?,?,?,?)",
                       job, kind, "running", "{}", str(self.paths.runs / job), 0, submitted)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec) VALUES(?,?,0,'pending',?)",
                       job, task.name, json.dumps(task.to_dict()))

    def row(self, job):
        return self.d.store.one("SELECT state, host, reason, spec FROM tasks WHERE job=?", job)

    def cargo(self, *command, **kw):
        return Task(name="test", argv=["python3", "snaprun.py", "--", *command], threads=4,
                    meta=dict(kind="cargo-test"), **kw)

    def fill_desktop(self):
        test_fair.FairTests.task(self, "busy", "sim", state="running", host="desktop", threads=8)

    def test_a_host_without_or_with_another_toolchain_is_barred_until_the_probe_shows_a_match(self):
        far = self.far()
        local = toolchain.local_toolchain()
        self.fill_desktop()
        self.insert("suite", self.cargo("cargo", "test", "-p", "x"))
        for probe in ("", f"toolchain 0.0.1-{TRIPLE}\n"):
            with self.subTest(probe=probe):
                self.probe(far, probe)
                self.d.schedule()
                self.assertEqual(self.launched, [])
                reason = self.row("suite")["reason"]
                self.assertIn(f"far lacks labd rust {local} (lab bootstrap far)", reason)
        self.probe(far, f"toolchain 0.0.1-{TRIPLE}\ntoolchain {local}-{TRIPLE}\n")
        self.d.schedule()
        self.assertEqual(self.launched, [("suite", "test", "far")])

    def test_a_desktop_rustc_change_bars_the_host_again(self):
        far = self.far()
        self.probe(far, f"toolchain {toolchain.local_toolchain()}-{TRIPLE}\n")
        task = self.cargo("cargo", "build")
        self.assertTrue(could_ever_fit(task, far))
        with patch("labkit.toolchain.local_toolchain", return_value="99.0.0"):
            self.assertFalse(could_ever_fit(task, far))
            self.probe(far, f"toolchain 99.0.0-{TRIPLE}\n")
            self.assertTrue(could_ever_fit(task, far))

    def test_nextest_is_gated_the_same_way(self):
        far = self.far()
        self.probe(far, f"toolchain {toolchain.local_toolchain()}-{TRIPLE}\n")
        nextest = self.cargo("cargo", "nextest", "run")
        plain = self.cargo("cargo", "test")
        self.assertFalse(could_ever_fit(nextest, far))
        self.assertTrue(could_ever_fit(plain, far))
        self.probe(far, f"toolchain {toolchain.local_toolchain()}-{TRIPLE}\nnextest 0.9.149\n")
        self.assertTrue(could_ever_fit(nextest, far))
        # nextest without labd's rust is not enough either.
        self.probe(far, "nextest 0.9.149\n")
        self.assertFalse(could_ever_fit(nextest, far))

    def test_a_cargo_job_kept_home_for_lack_of_a_remote_toolchain_says_so_in_status(self):
        far = self.far()
        self.probe(far, "")
        self.insert("suite", self.cargo("cargo", "test"))
        self.insert("plain", Task(name="test", argv=["sleep", "1"], threads=2), submitted=2, kind="command")
        self.d.schedule()
        placed = dict(((job, host) for job, _, host in self.launched))
        self.assertEqual(placed["suite"], "desktop")
        note = json.loads(self.row("suite")["spec"])["meta"]["toolchain_note"]
        self.assertIn("far lacks labd rust", note)
        self.assertIn("lab bootstrap far", note)
        self.assertNotIn("toolchain_note", json.loads(self.row("plain")["spec"])["meta"])
        self.d.store.db.commit()
        out = io.StringIO()
        with contextlib.redirect_stdout(out), patch("labkit.cli.print_gpu_lanes", lambda *a: None):
            cli.cmd_status(SimpleNamespace(limit=50, all=False, recent=8, json=False), self.paths)
        self.assertIn(note, out.getvalue())

    def test_a_down_unprobed_host_admits_planning_and_an_up_one_does_not(self):
        far = self.far()
        task = self.cargo("cargo", "test", hosts=["far"])
        far.up, far.probed_tools = False, None       # labd just started: no probe yet
        self.assertTrue(self.d.placeable(task))
        far.up, far.probed_tools = True, []
        self.assertFalse(self.d.placeable(task))


if __name__ == "__main__":
    unittest.main()
