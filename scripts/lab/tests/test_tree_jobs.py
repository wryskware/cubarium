"""Tree jobs (LAB-ANY-GPU, 2026-12-06). The owner: "make the capture jobs able to run on the remote cards
too!!! stop depending on local files! we can copy them!". Expectations from those words and the
coordinator's brief, not from the code's output:

- a job that names its checkout (`tree`), what it reads (`files`) and where it writes (`outputs`) is not
  pinned to the desktop: it may be placed on another host's card;
- there it runs the checkout's commit, with the files it reads staged and every literal local path in
  its scripts pointing at the copies; its outputs come home to the same folder;
- a literal local path its scripts name that nothing stages keeps it on the desktop, and says which;
- a `home` step runs on the desktop after the run.

Fakes at the boundaries only: the ssh transports and card probes (tests/test_remote_lanes.py,
tests/test_any_card.py), a throwaway git repository, a transfer.Recorder for the remote launch.
"""

import json
import os
from pathlib import Path
import subprocess
import sys

import test_any_card as anycard
from labkit import snaprun
from labkit.daemon import Daemon
from labkit.transfer import Recorder

PORTRUN = Path(__file__).resolve().parents[1] / "labkit" / "portrun.py"
REAL_RUN = subprocess.run   # the card fakes patch subprocess.run itself; git and portrun are real


def git(tree, *args):
    REAL_RUN(["git", "-C", str(tree), *args], check=True, capture_output=True,
                   env=dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t", GIT_COMMITTER_NAME="t",
                            GIT_COMMITTER_EMAIL="t@t"))


class TreeJobCase(anycard.AnyCardCase):
    def probe(self, argv, **kw):
        if argv[0] in ("nvidia-smi", "pgrep"):
            return super().probe(argv, **kw)
        return REAL_RUN(argv, **kw)

    def setUp(self):
        super().setUp()
        self.tree = self.root / "worktrees" / "clouds"
        (self.tree / "assets/voxel-textures").mkdir(parents=True)
        (self.tree / "assets/voxel-textures/bark.png").write_text("png")
        (self.tree / "config").mkdir()
        (self.tree / "config/terrarium.toml").write_text("x = 1\n")
        git(self.tree.parent, "init", "-q", str(self.tree))
        git(self.tree, "add", "-A")
        git(self.tree, "commit", "-qm", "base")
        self.save = self.root / "scratch" / "HORIZON" / "world5"
        self.save.mkdir(parents=True)
        (self.save / "meta.json").write_text("{}")
        self.out = self.root / "scratch" / "CLOUDS"
        self.out.mkdir(parents=True)
        self.capture = self.out / "capture.sh"
        self.capture.write_text(f"cd {self.tree} || exit 1\nS={self.out}\n"
                                f"render --save {self.save} --config config/terrarium.toml --out \"$S/cap\"\n")
        (self.out / "sheet.sh").write_text(f"S={self.out}\npython3 \"$S/make_sheet.py\"\n")
        # The 5090 busy and the app open: the run goes to vesper if it may.
        self.comfy_computing()
        self.game = True

    def submit(self, job="tj", **extra):
        spec = dict(kind="command", tree=str(self.tree), argv=["bash", str(self.capture)], outputs=str(self.out),
                    files=[str(self.save)], gpu=True, vram_gb=4, threads=2, mem_gb=4,
                    home=["bash", str(self.out / "sheet.sh")], done_marker="DONE", _cwd=str(self.root))
        spec.update(extra)
        self.d.insert_job(job, spec)
        self.d.plan_jobs()
        # The commit's source archive, as labd's source provider leaves it (kinds/build.py).
        archive = self.root / "source.tar"
        archive.write_text("tar")
        for row in self.d.store.q("SELECT spec FROM tasks WHERE job=?", job):
            for key in json.loads(row["spec"])["inputs"]:
                self.d.store.x("INSERT OR IGNORE INTO artifacts(key,path) VALUES(?,?)", key, str(archive))
        self.d.store.update("jobs", dict(id=job), state="running")   # its inputs resolved
        return {r["name"]: json.loads(r["spec"]) for r in self.d.store.q("SELECT name, spec FROM tasks WHERE job=?", job)}


class TreeJobTests(TreeJobCase):
    def test_a_tree_job_is_not_pinned_home_and_runs_on_a_remote_card(self):
        tasks = self.submit()
        run = tasks["run"]
        self.assertFalse(run["meta"].get("local_inputs"))
        self.assertFalse(run["local_only"])
        self.d.schedule()
        self.assertEqual((self.state("tj", "run"), self.row("tj", "run")["host"]), ("running", "vesper"))
        self.assertEqual(self.started["tj"].gpu, "3080ti")

    def test_remote_launch_builds_the_commit_and_rewrites_the_scripts_local_paths(self):
        self.submit()
        self.d.schedule()
        job = self.d.job("tj")
        view = job.tasks["run"]
        recorder = Recorder()
        spec, _, _ = Daemon.prepare(self.d, job, view, self.started["tj"], self.d.host("vesper"), -1, recorder)
        argv = spec["argv"]
        commit = REAL_RUN(["git", "-C", str(self.tree), "rev-parse", "HEAD"], capture_output=True,
                                text=True).stdout.strip()
        self.assertIn("snaprun.py", argv[1])
        self.assertEqual(argv[argv.index("--commit") + 1], commit)
        self.assertIn("--link-target", argv)
        self.assertIn("portrun.py", " ".join(argv))
        remote_out = argv[argv.index("--out") + 1]
        self.assertEqual(argv[-1], f"{remote_out}/capture.sh")   # the script as uploaded with the outputs
        self.assertFalse(str(self.root / "scratch") in " ".join(argv))
        written = [op for op in recorder.ops if op[0] == "run" and ".portable/run.json.tmp" in op[1]]
        self.assertEqual(len(written), 1)
        body = written[0][1]
        paths = json.loads(body[body.index("<<'LABD_EOF'\n") + 13:body.index("\nLABD_EOF")])
        self.assertEqual(paths["map"][str(self.tree)], "{TREE}")
        self.assertEqual(paths["map"][str(self.out)], remote_out)
        self.assertTrue(paths["map"][str(self.save.resolve())].startswith(str(self.root / "vesper")))
        self.assertIn(f"{remote_out}/capture.sh", paths["scripts"])
        self.assertIn("assets/voxel-textures", paths["links"])
        puts = {op[1] for op in recorder.ops if op[0] in ("put", "put_dir")}
        self.assertIn(str(self.save.resolve()), puts)

    def test_home_step_runs_on_the_desktop_after_the_run_and_finishes_the_job(self):
        tasks = self.submit()
        home = tasks["run-home"]
        self.assertEqual(home["deps"], ["run"])
        self.assertTrue(home["local_only"])
        self.assertFalse(home["gpu"])
        self.assertEqual(home["done_marker"], "DONE")
        self.assertIsNone(tasks["run"]["done_marker"])

    def test_a_local_path_nothing_stages_keeps_it_home_and_says_which(self):
        stray = self.root / "scratch" / "OTHER" / "palette.json"
        stray.parent.mkdir(parents=True)
        stray.write_text("{}")
        self.capture.write_text(self.capture.read_text() + f"cat {stray}\n")
        spec = dict(kind="command", tree=str(self.tree), argv=["bash", str(self.capture)], outputs=str(self.out),
                    gpu=True, vram_gb=4, _cwd=str(self.root))
        checked = self.d.kinds["command"].validate(dict(spec), self.d.ctx)
        self.assertIn(str(stray), " ".join(checked["portable_notes"]))
        tasks = self.submit("stray", files=[str(self.save)])
        self.assertTrue(tasks["run"]["meta"]["local_inputs"])

    def test_cargo_in_the_script_is_a_need_for_labds_rust_there(self):
        self.capture.write_text(self.capture.read_text() + "cargo nextest run -p cubarium-gpu\n")
        tasks = self.submit("rusty")
        self.assertIn("rust", tasks["run"]["needs"])
        self.assertIn("nextest", tasks["run"]["needs"])


class PortrunTests(TreeJobCase):
    def test_portrun_links_staged_files_and_rewrites_whole_paths_only(self):
        tree = self.root / "remote" / "trees" / "abc"
        (tree / "assets").mkdir(parents=True)
        staged = self.root / "remote" / "jobs" / "tj" / "inputs"
        (staged / "tree/assets/voxel-textures").mkdir(parents=True)
        (staged / "world5").mkdir(parents=True)
        out = self.root / "remote" / "jobs" / "tj" / "run"
        out.mkdir(parents=True)
        script = out / "capture.sh"
        script.write_text(self.capture.read_text() + f"echo ok > {self.out}-check.png\n")
        paths = self.root / "remote" / "paths.json"
        paths.write_text(json.dumps(dict(
            map={str(self.tree): "{TREE}", str(self.out): str(out), str(self.save): str(staged / "world5")},
            scripts=[str(script)], links={"assets/voxel-textures": str(staged / "tree/assets/voxel-textures")},
            out=str(out))))
        done = REAL_RUN([sys.executable, str(PORTRUN), "--paths", str(paths), "--", "cat", str(script)],
                              cwd=tree, capture_output=True, text=True, timeout=30)
        self.assertEqual(done.returncode, 0, done.stderr)
        text = done.stdout
        self.assertIn(f"cd {tree} ", text)
        self.assertIn(f"S={out}\n", text)
        self.assertIn(f"--save {staged / 'world5'} ", text)
        # A sibling path sharing the outputs' prefix is not the outputs folder: left as written.
        self.assertIn(f"{self.out}-check.png", text)
        self.assertEqual((tree / "assets/voxel-textures").resolve(), (staged / "tree/assets/voxel-textures").resolve())

    def test_snaprun_links_the_trees_target_to_the_hosts_shared_one(self):
        tree = self.root / "t2"
        tree.mkdir()
        shared = self.root / "shared-target"
        snaprun.link_target(tree, str(shared))
        self.assertTrue((tree / "target").is_symlink())
        self.assertEqual((tree / "target").resolve(), shared.resolve())
        self.assertFalse(snaprun.is_subvolume(tree / "target"))   # the janitor never deletes the shared one
