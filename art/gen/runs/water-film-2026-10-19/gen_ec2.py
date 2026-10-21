"""EC2-MOVE-2 (2026-10-20): the four wf-probe2 runs (specs/wf-probe-{base,film}-s{1,2}.toml) as labd `command` jobs on EC2.

probe.sh builds the worktree's untracked floor_water example in place and copies the tree's
config/desktop/terrarium-wide.toml; neither works on a remote host. Instead:
- binary: a snapshot commit per tree = that tree's HEAD + its untracked crates/cubarium/examples/floor_water.rs
  (git commit-tree on a temporary index; worktree and branch untouched; kept by refs/labd/snap/<sha>),
  built natively for aarch64 by labd. The two trees' floor_water.rs are identical.
- config: the command kind stages no files, so the config rides in an existing labd source tarball
  (source:CONFIG_SRC, a `git archive` labd already holds) whose config/desktop/terrarium-wide.toml is
  byte-identical (same blob) to both trees' HEAD copy; write() asserts that.
Same seed, minutes (120), dump minutes, threads (6) and water_every (1) as probe.sh.

Outputs: ec2/out/wf-probe2-<arm>-s<seed>/probe/{log.csv,m*.txt,DONE,config.toml,source.txt}, the same
files as the desktop's runs/lab/<job>/probe (no build.log: labd's build job holds that).
    python3 -I gen_ec2.py           # writes ec2/specs/wf-probe2-ec2-*.toml
"""
import json
import pathlib
import subprocess
import tomllib

D = pathlib.Path(__file__).resolve().parent
E = D / "ec2"
REPO = pathlib.Path("/home/wrysk/wryskware/cubarium")
WT = REPO / ".claude/worktrees"
ARMS = {"base": ("water-film-base", "3a06072c6bc98dfc92795edf841c8a127814e739"),
        "film": ("water-film", "ac0ac5ea7f968f9fe8a2d68e1736ff3bd56a025e")}
CONFIG = "config/desktop/terrarium-wide.toml"
CONFIG_SRC = "efb0042072fb8b81948ad7daafec54912a1cd3be"
DUMPS = "0,20,45,50,55,60,80,100,120"
SCRIPT = ('set -e; o="$1/probe"; mkdir -p "$o"; printf "%s\\n" "$5" > "$o/source.txt"; '
          f'tar -xOf "$2" {CONFIG} > "$o/config.toml"; '
          f'exec "$3" "$o" "$o/config.toml" "$4" 120 "{DUMPS}" 6 1')


def blob(rev, path):
    return subprocess.check_output(["git", "-C", str(REPO), "rev-parse", f"{rev}:{path}"], text=True).strip()


def spec(arm, seed):
    tree, snap = ARMS[arm]
    base = subprocess.check_output(["git", "-C", str(REPO), "rev-parse", f"{snap}^"], text=True).strip()
    assert blob(snap, CONFIG) == blob(CONFIG_SRC, CONFIG), (arm, "config differs from the carrier tarball")
    note = f"{snap} = {tree} HEAD {base} + untracked floor_water.rs (EC2-MOVE-2 snapshot, aarch64)"
    return dict(name=f"wf-probe2-ec2-{arm}-s{seed}", kind="command", hosts=["ec2"],
                out=str(E / "out" / f"wf-probe2-{arm}-s{seed}"),
                binary=dict(tree=str(WT / tree), commit=snap, name="floor_water", package="cubarium",
                            example="floor_water", arch="aarch64"),
                argv=["bash", "-c", SCRIPT, "wf-probe", "{out}", "{input:source:" + CONFIG_SRC + "}", "{bin}",
                      str(seed), note],
                inputs=["source:" + CONFIG_SRC],
                threads=6, mem_gb=6, l3=True, est_h=1.5, timeout_h=3, done_marker="probe/DONE")


def toml(value):
    if isinstance(value, dict):
        return "{ " + ", ".join(f"{k} = {toml(v)}" for k, v in value.items()) + " }"
    return json.dumps(value)


def write():
    (E / "specs").mkdir(parents=True, exist_ok=True)
    for arm in ARMS:
        for seed in (1, 2):
            s = spec(arm, seed)
            text = "\n".join(f"{k} = {toml(v)}" for k, v in s.items()) + "\n"
            path = E / "specs" / f"{s['name']}.toml"
            path.write_text(text)
            assert tomllib.loads(text) == json.loads(json.dumps(s)), path
            print(path)


if __name__ == "__main__":
    write()
