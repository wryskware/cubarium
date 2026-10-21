"""Write each arm's harvest spec and labd command spec (HARVEST-PROBE first submission)."""
import json, pathlib
D = pathlib.Path(__file__).resolve().parent
BIN_COMMIT = "1fbcc494"
TREE = "/home/wrysk/wryskware/cubarium/.claude/worktrees/harvest-probe"
H0, H1, H2 = 363, 408, 438          # harvest from, light from, end (absolute sim minutes)
LIGHT = 0.25
SEEDS = (1, 3)
PATHS = {
    "fruit": dict(kind="fruit", rates=(3, 9, 20), extra='sources = ["lanternberry", "vine"]\n'),
    "fell": dict(kind="fell", rates=(2, 6, 15), extra='species = "vaulttree"\n'),
    "hunt": dict(kind="hunt", rates=(1, 4, 10), extra='lineage = "frondgrazer"\nadults_only = true\n'),
}
arms = []
for seed in SEEDS:
    arms.append(dict(arm=f"control-s{seed}", path="control", rate=0, seed=seed))
    for p, c in PATHS.items():
        for r in c["rates"]:
            arms.append(dict(arm=f"{p}-{r}-s{seed}", path=p, rate=r, seed=seed))
(D / "specs").mkdir(exist_ok=True)
(D / "arms").mkdir(exist_ok=True)
for a in arms:
    h = D / "specs" / f"{a['arm']}.harvest.toml"
    text = f"# HARVEST-PROBE arm {a['arm']}: harvest m{H0}-m{H1} at the rate, light m{H1}-m{H2} at {LIGHT} of it\nseed = {a['seed']}\n"
    if a["path"] != "control":
        c = PATHS[a["path"]]
        for name, r, lo, hi in (("take", a["rate"], H0, H1), ("light", a["rate"] * LIGHT, H1, H2)):
            text += f'\n[[take]]\nname = "{name}"\nkind = "{c["kind"]}"\n{c["extra"]}rate_per_h = {r}\nfrom_min = {lo}\nto_min = {hi}\n'
    h.write_text(text)
    arm_dir = D / "arms" / a["arm"]
    start = D / "starts" / f"s{a['seed']}-m363"
    hours = (H2 - H0) / 60
    sh = (f"ln -sfn {{out}} {arm_dir} && "
          f"chrt -i 0 nice -n 19 {{bin}} {hours} load={start} harvest={h} harvest_out={{out}}/harvest.csv "
          f"run={{out}}/run check_min=3 segment_min=25 keep=1 threads=3 > {{out}}/census.csv 2> {{out}}/err.log "
          f"&& echo done > {{out}}/DONE; python3 -I {D}/read.py --finish || true")
    spec = dict(name=f"harvest-{a['arm']}", kind="command", argv=["/bin/sh", "-c", sh],
                binary=dict(commit=BIN_COMMIT, name="voxel_census", tree=TREE),
                threads=3, mem_gb=6, l3=True, est_h=1.5, timeout_h=4, hosts=["desktop"],
                done_marker="DONE", fail_marker="run/FAILED",
                liveness=dict(stall_min=30, paths=["census.csv"]))
    import tomllib  # validate by round trip below
    lines = [f'{k} = {json.dumps(v)}' for k, v in spec.items() if not isinstance(v, dict)]
    for k, v in spec.items():
        if isinstance(v, dict):
            lines.append(f"{k} = {{ " + ", ".join(f"{kk} = {json.dumps(vv)}" for kk, vv in v.items()) + " }")
    (D / "specs" / f"{a['arm']}.lab.toml").write_text("\n".join(lines) + "\n")
    tomllib.loads((D / "specs" / f"{a['arm']}.lab.toml").read_text())
(D / "arms.json").write_text(json.dumps(dict(h0=H0, h1=H1, h2=H2, light=LIGHT, arms=arms), indent=1))
print(len(arms), "arms")
