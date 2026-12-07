"""The source archive a remote cargo-test or tree job unpacks carries every tracked file under assets/.

RENDER-OFFDESK, 2026-12-07: the archive left out assets/voxel-textures, so on vesper and wardian the
render check's renderer drew solid faces and plain vine cells ("no face textures at ...") and three
vine tests failed that pass on the desktop. The bulk folders (art, design, runs, ...) stay out. A
throwaway git repo; the recipe's own argv is run.
"""

from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest

from labkit.kinds import build


def git(repo, *args):
    subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)


class SourceArchiveTests(unittest.TestCase):
    def test_tracked_assets_ship_and_bulk_folders_stay_out(self):
        with tempfile.TemporaryDirectory(prefix=".source-test-", dir=Path(__file__).resolve().parents[3]) as d:
            repo, out = Path(d) / "repo", Path(d) / "out"
            out.mkdir()
            files = ["Cargo.toml", "assets/voxel-textures/lod/12/bark-side-0.png", "assets/atelier/pack.ron",
                     "assets/fine-rigs/rig.json", "art/gen/big.png", "design/plan.md", "runs/x/log.txt"]
            for rel in files:
                (repo / rel).parent.mkdir(parents=True, exist_ok=True)
                (repo / rel).write_text(rel)
            git(repo, "init", "-q")
            git(repo, "add", ".")
            git(repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "fixture")
            commit = subprocess.run(["git", "-C", str(repo), "rev-parse", "HEAD"], check=True,
                                    capture_output=True, text=True).stdout.strip()
            spec = build.source("source:x", dict(repo=str(repo), commit=commit), None)
            argv = [a.replace("{out}", str(out)) for a in spec["argv"]]
            subprocess.run(argv, check=True, capture_output=True, cwd=repo)
            with tarfile.open(out / "source.tar") as tar:
                names = {m.name for m in tar.getmembers() if m.isfile()}
            self.assertEqual(names, {"Cargo.toml", "assets/voxel-textures/lod/12/bark-side-0.png",
                                     "assets/atelier/pack.ron", "assets/fine-rigs/rig.json"})


if __name__ == "__main__":
    unittest.main()
