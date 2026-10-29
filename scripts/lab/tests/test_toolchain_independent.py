"""Independent toolchain contracts from LAB-TOOLCHAIN-TESTS (2026-10-28).

Execute generated shell with fake Rust tools and an allowlisted PATH. Scheduling
uses a temporary database and recorded launches: no SSH, installs, or live jobs.
Versions and resource sizes below are fixture inputs, not production defaults.
"""

import contextlib
from dataclasses import replace
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from labkit import cli, toolchain
from labkit.core import Task
from labkit.daemon import Daemon, parse_probe
from labkit.hosts import Inventory, Usage, fits
from labkit.kinds.build import Build
from labkit.kinds.cargo_test import CargoTest
from labkit.store import Paths
from labkit.transfer import Recorder


OLD, NEW = "1.2.3", "1.2.4"
TRIPLE = "x86_64-unknown-linux-gnu"


class IndependentToolchainTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix=".toolchain-independent-",
                                           dir=Path(__file__).resolve().parents[3])
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name)
        self.home = self.base / "home"
        self.home.mkdir()
        self.root = self.home / "lab space"
        self.bin = self.base / "bin"
        self.bin.mkdir()
        # No real cargo/rustup/curl/SSH can be reached, even by a broken wrapper.
        for name in ("bash", "sh", "cat", "mkdir", "cp", "date", "hostname", "tee", "sed", "head", "mktemp"):
            (self.bin / name).symlink_to(shutil.which(name))
        self.executable(self.bin / "cargo", 'echo SYSTEM-CARGO; exit 91\n')
        self.desktop_version(OLD)
        self.env = dict(HOME=str(self.home), PATH=str(self.bin),
                        CARGO_HOME=str(self.home / "unrelated-cargo"),
                        RUSTUP_HOME=str(self.home / "unrelated-rust"),
                        RUSTUP_TOOLCHAIN="9.9.9", TMPDIR=str(self.base),
                        FAKES=str(self.base / "fakes"))
        self.patching(patch.dict(os.environ, self.env))
        self.patching(patch.dict(toolchain._cache, {}, clear=True))
        self.paths = Paths(self.base / "state", self.base / "cache", self.base / "runs",
                           self.base / "hosts.toml", repo=self.base)
        self.paths.hosts.write_text(
            '[build]\nthreads=2\nmem_gb=2\nslots=0\n'
            '[hosts.desktop]\ncpus=8\ngroups=[8]\ntools=[]\n'
            f'root={json.dumps(str(self.base / "desktop"))}\n'
            'max_cpu_fraction=1\nreserve_cpus=0\nmax_mem_gb=16\n'
            '[hosts.remote]\nkind="ssh"\naddress="remote.invalid"\n'
            f'root={json.dumps(str(self.root))}\ncpus=8\ngroups=[8]\ntools=[]\n'
            'max_cpu_fraction=1\nreserve_cpus=0\nmax_mem_gb=16\n'
            '[hosts.cloud]\nkind="ec2"\naddress="cloud.invalid"\n'
            f'root={json.dumps(str(self.base / "cloud"))}\ncpus=8\ngroups=[8]\n')
        self.patching(patch("labkit.launch.LocalTransport.run", side_effect=AssertionError("host command")))
        self.patching(patch("labkit.launch.SshTransport.run", side_effect=AssertionError("SSH")))
        self.d = Daemon(self.paths, Inventory.load(self.paths.hosts), kinds={}, clock=lambda: 1000)
        self.addCleanup(self.d.store.db.close)
        self.addCleanup(self.d.pool.shutdown, wait=False)
        self.addCleanup(self.d.xfer.shutdown, wait=False)
        self.d.pool.submit = Mock(side_effect=AssertionError("background work"))
        self.d.xfer.submit = Mock(side_effect=AssertionError("background transfer"))
        self.remote = self.d.inv.hosts["remote"]
        self.d.local_load = lambda: None
        self.patching(patch("labkit.daemon.mem_available_gb", return_value=100))

    def patching(self, patcher):
        result = patcher.start()
        self.addCleanup(patcher.stop)
        return result

    def executable(self, path, body, interpreter="/bin/sh"):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f"#!{interpreter}\n" + body)
        path.chmod(0o755)

    def desktop_version(self, version):
        self.executable(self.bin / "rustc", f"echo 'rustc {version} (fixture)'\n")

    def run_shell(self, argv, **kwargs):
        return subprocess.run(argv, env=self.env, capture_output=True, text=True, timeout=10, **kwargs)

    def private_rust(self, version=OLD):
        (self.root / "rustup/toolchains" / f"{version}-{TRIPLE}").mkdir(parents=True, exist_ok=True)
        self.executable(self.root / "cargo/bin/cargo",
                        'import json, os, sys\nprint(json.dumps({"argv": sys.argv[1:], '
                        '"env": dict(os.environ)}))\n', sys.executable)

    def cargo_test(self):
        spec = dict(repo=str(self.base), commit="a" * 40, pinned=True, dirty=False,
                    command=["cargo", "test", "--", "argument with spaces"])
        kind = CargoTest()
        kind.validate(spec, self.d.ctx)
        return kind.plan(SimpleNamespace(spec=spec), self.d.ctx)[0]

    def prepared_argv(self, task):
        # Keep prepare/substitution real; only record transfers and replace the
        # snapshot runner with a shell shim that execs the payload after `--`.
        self.d.ensure_tools = lambda *args: None
        self.d.launchers["remote"].python = "/bin/sh"
        self.executable(self.root / "tools/snaprun.py",
                        'while [ "$1" != -- ]; do shift; done; shift; exec "$@"\n')
        archive = self.base / "source.tar"
        archive.touch()
        job = SimpleNamespace(id="fixture", out=self.paths.runs / "fixture")
        view = SimpleNamespace(name=task.name, out=job.out / task.name)
        with patch.object(self.d.ctx, "artifact", return_value=archive):
            spec, _, _ = self.d.prepare(job, view, task, self.remote, -1, Recorder())
        return spec["argv"]

    def probe(self):
        done = self.run_shell(["bash", "-c", toolchain.probe_lines(str(self.root)) + "true"])
        self.assertEqual(done.returncode, 0, done.stderr)
        self.d.apply_probe(self.remote, parse_probe(done.stdout))

    def test_remote_cargo_uses_both_private_homes(self):
        self.private_rust()
        for task in (Task(name="command", argv=["cargo", "check", "argument with spaces"]), self.cargo_test()):
            with self.subTest(kind=task.name):
                done = self.run_shell(self.prepared_argv(task))
                self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
                result = json.loads(done.stdout)
                env = result["env"]
                self.assertEqual(env["CARGO_HOME"], str(self.root / "cargo"))
                self.assertEqual(env["RUSTUP_HOME"], str(self.root / "rustup"))
                self.assertEqual(env["RUSTUP_TOOLCHAIN"], OLD)
                self.assertEqual(env["PATH"].split(os.pathsep)[0], str(self.root / "cargo/bin"))
                self.assertEqual(result["argv"], task.argv[task.argv.index("cargo") + 1:])

    def test_missing_private_toolchain_never_uses_system_cargo(self):
        # Independently omit the proxy and the matching compiler; also try a
        # completely empty root. A system cargo is always available as a decoy.
        for state in ("empty", "wrong-version", "missing-proxy"):
            with self.subTest(state=state):
                if state == "wrong-version":
                    self.private_rust(NEW)
                elif state == "missing-proxy":
                    self.private_rust()
                    (self.root / "cargo/bin/cargo").unlink()
                for task in (Task(name="command", argv=["cargo", "check"]), self.cargo_test()):
                    done = self.run_shell(self.prepared_argv(task))
                    self.assertNotEqual(done.returncode, 0)
                    self.assertNotIn("SYSTEM-CARGO", done.stdout + done.stderr)
                    self.assertEqual(done.stdout, "", "cargo must never execute on a missing toolchain")
                    self.assertIn("lab bootstrap", done.stderr)
                    self.assertIn(OLD, done.stderr)
                    self.assertIn(str(self.root / "rustup"), done.stderr)

    def fake_installer(self):
        fakes = self.base / "fakes"
        self.executable(fakes / "rustup", '''
case "$1" in
  --version) echo 'rustup fixture' ;;
  toolchain)
    [ "$2" = install ] || exit 92
    echo "$3" >> "$CARGO_HOME/installs"
    mkdir -p "$RUSTUP_HOME/toolchains/$3-x86_64-unknown-linux-gnu" ;;
  *) exit 93 ;;
esac
''')
        self.executable(fakes / "rustc", 'echo "rustc ${1#+} (fixture)"\n')
        self.executable(fakes / "cargo", 'echo "EC2-CARGO $RUSTUP_TOOLCHAIN $*"\n')
        self.executable(fakes / "installer", '''
mkdir -p "$CARGO_HOME/bin" "$RUSTUP_HOME"
printf '%s\\n' "$@" >> "$CARGO_HOME/installer-args"
mktemp > "$CARGO_HOME/scratch-path"
for tool in cargo rustc rustup; do cp "$FAKES/$tool" "$CARGO_HOME/bin/$tool"; done
echo 'export PATH="$CARGO_HOME/bin:$PATH"' > "$CARGO_HOME/env"
# Model rustup-init's profile modification unless explicitly disabled.
case " $* " in *" --no-modify-path "*) ;; *) echo rustup >> "$HOME/.profile" ;; esac
''')
        self.executable(self.bin / "curl", 'cat "$FAKES/installer"\n')

    def outside_root(self):
        return {str(p.relative_to(self.base)): (p.lstat().st_mode,
                str(p.readlink()) if p.is_symlink() else
                hashlib.sha256(p.read_bytes()).hexdigest() if p.is_file() else None)
                for p in self.base.rglob("*") if not p.is_relative_to(self.root)}

    def test_bootstrap_is_confined_repeatable_and_additive(self):
        self.fake_installer()
        for name in (".bashrc", ".profile", ".bash_profile"):
            (self.home / name).write_text(f"# original {name}\n")
        before = self.outside_root()
        for version, installed in ((OLD, [OLD]), (OLD, [OLD]), (NEW, [OLD, NEW])):
            with self.subTest(version=version, installed=installed):
                done = self.run_shell(["bash", "-c", toolchain.bootstrap_script("~/lab space", version)])
                self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
                self.assertEqual(self.outside_root(), before, "bootstrap wrote outside the lab root")
                args = (self.root / "cargo/installer-args").read_text().splitlines()
                self.assertEqual(args.count("--no-modify-path"), 1, "rustup-init must run once")
                self.assertEqual((self.root / "cargo/installs").read_text().splitlines(), installed)
                self.assertEqual({p.name for p in (self.root / "rustup/toolchains").iterdir()},
                                 {f"{v}-{TRIPLE}" for v in installed})
                scratch = Path((self.root / "cargo/scratch-path").read_text().strip())
                self.assertTrue(scratch.is_relative_to(self.root), str(scratch))
                self.assertTrue((self.root / "logs/bootstrap.log").is_file())

    def test_bootstrap_rejects_local_and_ec2(self):
        transport = Mock()
        transport.run.return_value = SimpleNamespace(returncode=0, stdout="", stderr="")
        for host in ("desktop", "cloud", "ec2"):
            with self.subTest(host=host), contextlib.redirect_stdout(io.StringIO()):
                args = SimpleNamespace(host=host, toolchain=OLD, timeout=10, print=False)
                with self.assertRaisesRegex(ValueError, "owned ssh hosts"):
                    cli.cmd_bootstrap(args, self.paths, transport=transport)
        transport.run.assert_not_called()

    def test_cargo_placement_requires_matching_probe(self):
        tasks = [self.cargo_test(), Task(name="build", argv=["builder"], meta={"kind": "build"}),
                 Task(name="direct", argv=["cargo", "check"]),
                 Task(name="shell", argv=["bash", "-c", "cd project && cargo test"])]
        for installed in (None, NEW, OLD):
            if installed:
                self.private_rust(installed)
            self.probe()
            for task in tasks:
                with self.subTest(installed=installed, task=task.name):
                    self.assertEqual(fits(task, self.remote, Usage()) is not None, installed == OLD)

    def test_desktop_upgrade_invalidates_existing_probe(self):
        self.private_rust()
        self.probe()
        tasks = [Task(name="command", argv=["cargo", "check"]), self.cargo_test()]
        for task in tasks:
            self.assertIsNotNone(fits(task, self.remote, Usage()))
        self.desktop_version(NEW)
        self.assertEqual(toolchain.local_toolchain(max_age_s=0), NEW)
        # Keep both the old probe and the already planned tasks, as a queue does.
        for task in tasks:
            with self.subTest(task=task.name):
                self.assertIsNone(fits(task, self.remote, Usage()), "stale probe admitted queued " + task.name)
        self.private_rust(NEW)
        self.probe()
        for task in tasks:
            self.assertIsNotNone(fits(task, self.remote, Usage()))

    def test_system_nextest_is_an_additional_requirement(self):
        self.private_rust()
        self.probe()
        task = Task(name="nextest", argv=["cargo", "nextest", "run"])
        self.assertIsNone(fits(task, self.remote, Usage()))
        self.executable(self.bin / "cargo-nextest", "echo 'cargo-nextest 0.9.1 (fixture)'\n")
        self.probe()
        self.assertIsNotNone(fits(task, self.remote, Usage()), "system nextest must count")
        shutil.rmtree(self.root / "rustup")
        self.probe()
        self.assertIsNone(fits(task, self.remote, Usage()), "nextest alone is insufficient")

    def test_non_cargo_placement_needs_no_rust(self):
        self.probe()
        for argv in (["python3", "worker.py"], ["sh", "-c", "echo ready"]):
            with self.subTest(argv=argv):
                self.assertIsNotNone(fits(Task(name="plain", argv=argv), self.remote, Usage()))

    def test_ec2_native_build_installs_its_toolchain(self):
        self.fake_installer()
        self.d.ctx.arch = "x86_64"
        spec = dict(repo=str(self.base), commit="b" * 40, pinned=True, dirty=False,
                    arch="aarch64", package="fixture", bin="fixture", target="fixture")
        kind = Build()
        kind.validate(spec, self.d.ctx)
        task, = kind.plan(SimpleNamespace(spec=spec, state={}), self.d.ctx)
        cloud = replace(self.remote, name="native", kind="ec2", arch="aarch64", up=True, probed_tools=[])
        self.assertIsNotNone(fits(task, cloud, Usage()), "native EC2 must not require bootstrap")
        # EC2 starts with no rustup. Only its default homes differ from the owned-host fixture.
        self.env.update(CARGO_HOME=str(self.home / ".cargo"), RUSTUP_HOME=str(self.home / ".rustup"))
        runner = self.base / "native-snaprun"
        self.executable(runner, 'while [ "$1" != -- ]; do shift; done; shift; exec "$@"\n')
        argv = [a.replace("{python}", "/bin/sh").replace("{lab}/snaprun.py", str(runner)) for a in task.argv]
        done = self.run_shell(argv)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn(f"EC2-CARGO {OLD} build", done.stdout)
        self.assertEqual((self.home / ".cargo/installs").read_text().splitlines(), [OLD])
        self.assertTrue((self.home / ".rustup/toolchains" / f"{OLD}-{TRIPLE}").is_dir())

    def test_status_explains_desktop_placement(self):
        self.probe()
        task = Task(name="check", argv=["cargo", "check"])
        self.d.store.x("INSERT INTO jobs(id,kind,state,spec,out,submitted) VALUES(?,?,?,?,?,?)",
                       "kept-home", "command", "running", "{}", str(self.paths.runs / "kept-home"), 1)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec) VALUES(?,?,0,'pending',?)",
                       "kept-home", task.name, json.dumps(task.to_dict()))

        def record_launch(row, task, host, group):
            self.d.store.update("tasks", dict(job=row["job"], name=task.name),
                                state="running", host=host.name, grp=group, started=999)
            return True

        self.d.launch = record_launch
        self.d.schedule()
        row = self.d.store.one("SELECT host FROM tasks WHERE job='kept-home'")
        self.assertEqual(row["host"], "desktop")
        self.d.store.db.commit()
        out = io.StringIO()
        with contextlib.redirect_stdout(out), patch("labkit.cli.print_gpu_lanes"):
            cli.cmd_status(SimpleNamespace(limit=50, all=False, recent=8, json=False), self.paths)
        # Require the explanation on this task's line, not just on the host summary.
        line, = [line for line in out.getvalue().splitlines() if "kept-home/" in line]
        for detail in ("desktop", "remote", "lacks", f"rust {OLD}", "lab bootstrap remote"):
            self.assertIn(detail, line)


if __name__ == "__main__":
    unittest.main()
