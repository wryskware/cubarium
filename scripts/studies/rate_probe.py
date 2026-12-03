#!/usr/bin/env python3
"""Submit a headless census of founding animals on fresh and grown food.

The saved founders bring their original stomachs, reserves, eggs and larvae.
Adult thinning leaves eggs and larvae behind, so three otherwise equal saves
control those two founding stages separately. All measured windows run in full.
"""
import argparse
import csv
import fcntl
import filecmp
import json
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib

from vitals_summary import number, read_csv, weighted

HERE = Path(__file__).resolve()
ROOT = HERE.parents[2]
SCRATCH = Path("/build/scratch/RATE-PROBES")
SLOT = "/home/wrysk/.claude/jobs/56b379dc/tmp/cargo-slot.sh"
LAB = ROOT / "scripts/lab/lab"
NAMES = ("littershredder", "frondgrazer", "lanternjaw", "capgnawer", "loftstrider",
         "ripple-snail", "bellwing", "seedporter", "Veilhound", "colony", "colonist")
PACK = "Veilhound"
KEY = {n: ("chorister" if n == PACK else n) for n in NAMES}
VARIANTS = {
    "bodies": ["fauna.founders.bellwing.larva.founding_hosts=0", "fauna.founders.lanternjaw.founding_count=0"],
    "eggs": ["fauna.founders.bellwing.larva.founding_hosts=0"],
    "larvae": ["fauna.founders.lanternjaw.founding_count=0"],
}
PAIRS = [(PACK, "frondgrazer"), ("seedporter", "littershredder"), ("lanternjaw", "frondgrazer")]


def built(meta, commit, name):
    if not meta.is_file() or not (meta.parent / name).is_file():
        return False
    record = json.loads(meta.read_text())
    return record["commit"] == commit and name in record["files"]


def pinned_tools(commit):
    result = {}
    for name in ("light_probe", "voxel_census"):
        cached = Path("/build/labd/artifacts") / f"binary_{commit}_{platform.machine()}_{name}" / name
        if cached.is_file():
            result[name] = cached
            continue
        out = SCRATCH / "tools" / commit / name
        out.mkdir(parents=True, exist_ok=True)
        with (out / "build.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            if not built(out / "artifact/meta.json", commit, name):
                subprocess.run(["timeout", "270", SLOT, "env", f"TMPDIR={SCRATCH}", "python3",
                                ROOT / "scripts/lab/labkit/snaprun.py", "--repo", ROOT, "--commit", commit,
                                "--slots", "/build/labd/slots", "--slot-wait-s", "30", "--out", out,
                                "--artifact", f"{name}=release/examples/{name}", "--", "cargo", "build",
                                "--release", "-p", "cubarium", "--example", name], check=True)
        result[name] = out / "artifact" / name
    return result


def submit(args):
    sys.path.insert(0, str(ROOT / "scripts/lab"))
    from labkit.kinds.staging import pinned_config
    commit = subprocess.check_output(["git", "-C", ROOT, "rev-parse", "--verify", args.commit + "^{commit}"], text=True).strip()
    SCRATCH.mkdir(parents=True, exist_ok=True)
    bins = pinned_tools(commit)
    out = Path(tempfile.mkdtemp(prefix=f"{commit[:9]}-", dir=SCRATCH))
    config = pinned_config(ROOT, commit, args.preset, out / "source")
    helper = out / "rate_probe.py"
    shutil.copyfile(HERE, helper)
    shutil.copyfile(HERE.with_name("vitals_summary.py"), out / "vitals_summary.py")
    run = dict(kind="command", name=f"rate-probe-{commit[:9]}", cwd=str(ROOT), out=str(out / "lab"),
               threads=args.parallel * args.threads, mem_gb=1 + args.parallel, est_h=0.08,
               env={"TMPDIR": str(out), "CUBARIUM_WATER_GPU": "off", "PYTHONDONTWRITEBYTECODE": "1"},
               argv=[sys.executable, "-B", str(helper), "worker", str(ROOT), str(out), str(config), str(bins["voxel_census"]),
                     str(bins["light_probe"]), commit, str(args.seed), str(args.minutes), str(args.parallel), str(args.threads)])
    spec = out / "spec.json"
    spec.write_text(json.dumps(run, indent=2))
    subprocess.run([LAB, "submit", spec], check=True)
    print(f"TSV {out}/rates.tsv\nPrinted table {out}/lab/run/stdout.log")


def simulate(binary, folder, slot, threads, args):
    folder.mkdir(parents=True, exist_ok=True)
    cmd = [sys.executable, ROOT / "scripts/run-study.py", "--slot", str(slot), "--",
           binary, *args, f"threads={threads}"]
    with (folder / "census.csv").open("w") as data, (folder / "stderr.log").open("w") as err:
        subprocess.run(cmd, cwd=folder, stdout=data, stderr=err, check=True)


def thin(folder, keep):
    folder.mkdir(parents=True, exist_ok=True)
    edit = folder / "edit.toml"
    edit.write_text("".join(f'[[thin]]\nlineage = "{KEY[n]}"\nkeep = 0\n' for n in NAMES if n not in keep))
    return f"edit={edit}"


def census_rows(folder):
    return read_csv(folder / "census.csv", ["sim_min", "standing_foliage"])


def validate(census, keep, start, minutes):
    if [float(r["sim_min"]) for r in census] != list(range(start, start + minutes + 1)):
        raise ValueError("census did not record every requested minute")
    for r in census:
        for n in NAMES:
            if n not in keep and (int(r["founders_" + KEY[n]]) or int(r["eggs_" + KEY[n]])):
                raise ValueError(f"{n} present in {keep} at minute {r['sim_min']}")
        if "bellwing" not in keep and float(r["larva_mass"]) > 0:
            raise ValueError(f"bellwing larvae present at minute {r['sim_min']}")


def stock(row, lineage):
    columns = {
        "frondgrazer": ["edible_foliage"], "loftstrider": ["edible_foliage"],
        "littershredder": ["litter"], "ripple-snail": ["film_organic"],
        "seedporter": ["lantern_fruit", "vine_fruit", "nut_standing"],
        "bellwing": ["bloom_nectar", "vine_nectar"], PACK: ["carrion"], "lanternjaw": ["carrion"],
    }.get(lineage)
    return sum(float(row[c]) for c in columns) if columns else None


def summarize(folder, scene, keep, start, minutes, caps):
    census = census_rows(folder)
    validate(census, keep, start, minutes)
    vitals = read_csv(folder / "vitals/vitals.csv", ["minute", "lineage", "intake_organic", "upkeep_organic", "motor_organic"])
    result = []
    for name in keep:
        key = KEY[name]
        rows = [r for r in vitals if r["lineage"] == key]
        if [float(r["minute"]) for r in rows] != list(range(start, start + minutes + 1)):
            raise ValueError(f"incomplete vitals for {name}")
        interval = rows[1:]
        body_s = sum(float(r["body_s"]) for r in interval)
        awake_s = sum(float(r["awake_body_s"]) for r in interval)
        body_minutes = body_s / 60
        intake, upkeep, motor = (sum(float(r[k]) for r in interval) / minutes
                                 for k in ("intake_organic", "upkeep_organic", "motor_organic"))
        net = intake - upkeep - motor
        ratio = intake / (upkeep + motor) if upkeep + motor else None
        first, last = rows[0], rows[-1]
        end_reserve = number(last, "fullness_p50")
        # Median fractional fullness times the endpoint's mean body capacity.
        typical = (end_reserve * float(census[-1]["body_" + key]) * caps[name]
                   if end_reserve is not None else None)
        empty = typical * (body_minutes / minutes) / -net if net < 0 and typical is not None else None
        data = dict(scene=scene, lineage=name, start_n=int(first["n"]), end_n=int(last["n"]),
                    intake=intake, upkeep=upkeep, move_cost=motor, net=net, ratio=ratio,
                    feed=weighted(interval, "feeding_share", "awake_body_s"),
                    moving=weighted(interval, "moving_share", "awake_body_s"),
                    asleep=(body_s - awake_s) / body_s if body_s else None, stomach=weighted(interval, "stomach_fill_mean"),
                    reserve_start=number(first, "fullness_p50"), reserve_end=end_reserve, empty_min_est=empty,
                    stock_start=stock(census[0], name), stock_end=stock(census[-1], name),
                    eggs_start=int(census[0]["eggs_" + key]), body_minutes=body_minutes,
                    standing_foliage_start=float(census[0]["standing_foliage"]),
                    standing_foliage_end=float(census[-1]["standing_foliage"]),
                    left_at_kill_kg=None,
                    kills_h=None, carrion_eaten_kg=None, carrion_left_kg=None)
        if len(keep) == 2 and name == keep[0]:
            kills = "kills_" + key + "_" + KEY[keep[1]]
            eaten = "carrion_eaten_" + key
            data.update(kills_h=(int(census[-1][kills]) - int(census[0][kills])) * 60 / minutes,
                        carrion_eaten_kg=float(census[-1][eaten]) - float(census[0][eaten]),
                        carrion_left_kg=float(census[-1]["carrion"]))
            if name == PACK:
                away = "hound_kills_left_organic"
                data["left_at_kill_kg"] = float(census[-1][away]) - float(census[0][away])
        data["flag"] = "LOW" if ratio is not None and ratio < 1 else ("NO SPEND" if ratio is None else "")
        result.append(data)
    return result


def display(v):
    return "-" if v is None else f"{v:.3g}"


def diagnosis(r, grown=None):
    a, b = r["stock_start"], r["stock_end"]
    evidence = (f"food kg {display(a)} to {display(b)}, feeding {display(r['feed'])}, "
                f"moving {display(r['moving'])}, asleep {display(r['asleep'])}, stomach {display(r['stomach'])}")
    if r["intake"] == 0 and (r["reserve_end"] or 0) >= .99 and (r["stomach"] or 0) > .5:
        limit = "gut still supplied by founding stores"
    elif r["kills_h"] is not None and r["kills_h"] == 0 and r["lineage"] in (PACK, "lanternjaw") and not b:
        limit = "finding and catching prey"
    elif a == 0 and b == 0 and r["intake"] == 0:
        limit = "food stock"
    elif (grown and grown["ratio"] is not None and grown["ratio"] >= 1 and b
          and grown["stock_start"] is not None and grown["stock_start"] > a):
        limit = "finding and biting on founding food"
        evidence += f", grown food {display(grown['stock_start'])} kg gives intake/spend {display(grown['ratio'])}"
    elif (r["asleep"] or 0) > .5:
        limit = "sleep may restrict feeding"
    elif (r["stomach"] or 0) > .65:
        limit = "gut throughput may restrict intake"
    elif a is not None and b is not None and a > 0 and b < a * .25:
        limit = "food stock fell"
    elif b and (r["stomach"] or 0) < .35:
        limit = "finding and biting"
    else:
        limit = "food access or bite rate unresolved"
    return f"{limit} ({evidence})"


def write_table(out, rows):
    grown = {r["lineage"]: r for r in rows if r["scene"] == "grown"}
    for r in rows:
        paired = grown.get(r["lineage"]) if r["scene"] == "fresh" else None
        r["limit"] = diagnosis(r, paired) if r["flag"] == "LOW" else ""
    path = out / "rates.tsv"
    with path.with_suffix(".part").open("w") as stream:
        writer = csv.DictWriter(stream, rows[0].keys(), delimiter="\t")
        writer.writeheader()
        writer.writerows(rows)
    path.with_suffix(".part").replace(path)
    print("Rates are kg per lineage per world minute. Feed and move are shares of awake time.")
    print("Sleep includes rest. Gut and median reserve are fractions of capacity. Empty is minutes from the endpoint.")
    print("Lineage                Scene          in    up   move     net ratio  feed  move sleep   gut   R0   R1 empty")
    for r in rows:
        cells = [display(r[k]) for k in ("intake","upkeep","move_cost","net","ratio","feed","moving","asleep",
                                         "stomach","reserve_start","reserve_end","empty_min_est")]
        print(f"{r['lineage']:16} {r['scene']:24} " + " ".join(f"{c:>5}" for c in cells) + " " + r["flag"])
    for r in rows:
        if r["limit"]:
            print(f"{r['lineage']} {r['scene']}: {r['limit']}")
        if r["kills_h"] is not None:
            left = "" if r["left_at_kill_kg"] is None else f", {display(r['left_at_kill_kg'])} kg left at the kill site"
            print(f"{r['lineage']} {r['scene']}: {display(r['kills_h'])} prey kills/h, "
                  f"{display(r['carrion_eaten_kg'])} kg carrion eaten, {display(r['carrion_left_kg'])} kg still on ground{left}")


def worker(repo, out, config, census, founder, commit, seed, minutes, parallel, threads):
    global ROOT
    ROOT = Path(repo)
    out = Path(out)
    seed, minutes, parallel, threads = map(int, (seed, minutes, parallel, threads))
    start_time = time.monotonic()

    def founding(item):
        slot, (kind, sets) = item
        target = out / kind
        simulate(founder, target, slot, threads,
                 [f"config={config}", f"seed={seed}", "minutes=0", f"save={target}/start",
                  *["set=" + s for s in sets]])

    with ThreadPoolExecutor(parallel) as pool:
        list(pool.map(founding, enumerate(VARIANTS.items())))
    base = out / "bodies/start"
    for variant in ("larvae", "eggs"):
        for part in ("world.bin", "flora.bin"):
            if not filecmp.cmp(base / part, out / variant / "start" / part, shallow=False):
                raise ValueError(f"{variant} founders drew a different {part}")
    grown = out / "plants/start"

    def grow():
        folder = grown.parent
        simulate(census, folder, 0, threads, ["1", f"load={base}", thin(folder, ()), f"save={grown}"])
        validate(census_rows(folder), (), 0, 60)

    def scene(item):
        slot, (age, keep) = item
        label = age if len(keep) == 1 else "+".join(keep)
        folder = out / age / "-".join(keep)
        variant = "larvae" if "bellwing" in keep else "eggs" if "lanternjaw" in keep else "bodies"
        source = out / variant / "start"
        start = 60 if age == "grown" else 0
        fork = folder / "start"
        fork.mkdir(parents=True)
        for part in ("world.bin", "flora.bin", "minute", "fauna.bin"):
            origin = source if part == "fauna.bin" else grown if start else base
            (fork / part).symlink_to(origin / part)
        params = folder / "params.toml"
        simulate(census, folder, slot + 1, threads,
                 [str(minutes / 60), f"load={fork}", thin(folder, keep), f"vitals={folder}/vitals", f"params={params}"])
        meta = json.loads((folder / "vitals/meta.json").read_text())
        if not commit.startswith(meta["git_commit"]):
            raise ValueError(f"census version {meta['git_commit']} differs from {commit}")
        founders = tomllib.loads(params.read_text())["fauna"]["founders"]
        caps = {n: f["core"]["reserve_cap"] for n, f in zip(NAMES, founders, strict=True)}
        return summarize(folder, label, keep, start, minutes, caps)

    with ThreadPoolExecutor(parallel) as pool:
        growth = pool.submit(grow)
        fresh = [("fresh", (n,)) for n in NAMES] + [("pair", p) for p in PAIRS]
        futures = [pool.submit(scene, item) for item in enumerate(fresh)]
        growth.result()
        futures += [pool.submit(scene, (i, ("grown", (n,)))) for i, n in enumerate(NAMES)]
        rows = [row for future in futures for row in future.result()]
    for row in rows:
        row.update(commit=commit, preset=str(Path(config).relative_to(out / "source")), seed=seed, minutes=minutes)
    write_table(out, rows)
    print(f"One commit took {time.monotonic() - start_time:.1f} wall seconds.", flush=True)


if __name__ == "__main__":
    if sys.argv[1:2] == ["worker"]:
        worker(*sys.argv[2:])
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("commit")
        parser.add_argument("--preset", default="config/desktop/terrarium.toml", help="config path relative to the measured commit")
        parser.add_argument("--seed", type=int, default=3)
        parser.add_argument("--minutes", type=int, choices=range(1, 61), metavar="1..60", default=24)
        parser.add_argument("--parallel", type=int, choices=range(1, 13), default=12)
        parser.add_argument("--threads", type=int, choices=range(1, 4), default=1)
        submit(parser.parse_args())
