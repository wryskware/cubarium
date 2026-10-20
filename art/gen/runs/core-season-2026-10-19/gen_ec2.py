"""EC2-MOVE-2 (2026-10-20): cs-trans-main-s{1..4} (specs/cs-trans-main-sN.toml) as one labd `batch` job on EC2.

Why batch, not command: the command kind stages no files to a remote host (run_census.sh, the config);
batch stages its config (materialized from the pinned commit) and runs voxel_census itself.
Same binary (voxel_census at 241b205a, built natively for aarch64), config (configs/main-terrarium-wide.toml
is byte-identical to 241b205a:config/desktop/terrarium-wide.toml; write() asserts it), seeds 1-4, 5 h,
threads=4 and run flags (heuristic water_every=1 set=world.climate.dry_season_phase_days=0.75).
batch.py adds vitals= and staged checkpoints (check_min=3 segment_min=25 keep=1); --required is
batch.py's diagnostic roster only (241b205a's required-wide.toml, staged as a file).

Outputs: ec2/out/batch-task/batch/main/sN/{census.csv,err.log,run/,vitals}; batch DONE at
ec2/out/batch-task/batch/DONE. links() makes ec2/runs/cs-trans-main-sN/run -> that dir, so
    python3 -I analyze.py ec2/runs/cs-trans-main-s*        # reads RUN_DIR/run/census.csv
    python3 -I gen_ec2.py           # writes ec2/specs/cs-trans-main-ec2.toml (+ ec2/required-wide-241b205a.toml)
    python3 -I gen_ec2.py --links   # (re)makes ec2/runs/cs-trans-main-sN/run
"""
import json
import pathlib
import subprocess
import sys
import tomllib

D = pathlib.Path(__file__).resolve().parent
E = D / "ec2"
REPO = "/home/wrysk/wryskware/cubarium"
COMMIT = "241b205aa52648bedd82f7182ddf7ca3a88e8b45"
CONFIG = "config/desktop/terrarium-wide.toml"
SEEDS = (1, 2, 3, 4)


def show(path):
    return subprocess.check_output(["git", "-C", REPO, "show", f"{COMMIT}:{path}"])


def spec():
    assert show(CONFIG) == (D / "configs/main-terrarium-wide.toml").read_bytes(), "config snapshot differs"
    required = E / "required-wide-241b205a.toml"
    required.write_bytes(show("config/training/required-wide.toml"))
    args = ["--config", f"{REPO}/{CONFIG}", "--required", str(required), "--seeds", "1-4", "--hours", "5",
            "--threads", "4", "--stage", "check_min=3 segment_min=25 keep=1",
            "--arm", "main=heuristic water_every=1 set=world.climate.dry_season_phase_days=0.75"]
    return dict(name="cs-trans-main-ec2", kind="batch", hosts=["ec2"], out=str(E / "out"),
                binary=dict(tree=REPO, commit=COMMIT, name="voxel_census"),
                parallel=len(SEEDS), mem_gb=4 * len(SEEDS), est_h=6.5, timeout_h=8, stall_min=30, args=args)


def toml(value):
    if isinstance(value, dict):
        return "{ " + ", ".join(f"{k} = {toml(v)}" for k, v in value.items()) + " }"
    return json.dumps(value)


def write():
    (E / "specs").mkdir(parents=True, exist_ok=True)
    s = spec()
    text = "\n".join(f"{k} = {toml(v)}" for k, v in s.items()) + "\n"
    path = E / "specs" / f"{s['name']}.toml"
    path.write_text(text)
    assert tomllib.loads(text) == json.loads(json.dumps(s)), path
    print(path)


def links():
    for seed in SEEDS:
        run = E / "runs" / f"cs-trans-main-s{seed}"
        run.mkdir(parents=True, exist_ok=True)
        link = run / "run"
        link.unlink(missing_ok=True)
        link.symlink_to(E / "out/batch-task/batch/main" / f"s{seed}")
    print("ec2/runs/cs-trans-main-s*/run ->", E / "out/batch-task/batch/main")


if __name__ == "__main__":
    links() if "--links" in sys.argv else write()
