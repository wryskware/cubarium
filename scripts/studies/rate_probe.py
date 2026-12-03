#!/usr/bin/env python3
"""Submit a headless census of hungry founding animals on fresh and grown food.

Adult thinning leaves eggs and larvae behind, so three otherwise equal saves
control those two founding stages separately. All measured windows run in full.
"""
import argparse
import csv
import fcntl
import filecmp
import json
import math
import os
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
# Where runs and built tools land, and the wrapper that takes a lab build slot for the one cargo
# build a commit needs when its binaries are not cached. Both can be set from the environment.
SCRATCH = Path(os.environ.get("RATE_PROBE_SCRATCH", "/build/scratch/RATE-PROBES"))
SLOT = os.environ.get("RATE_PROBE_CARGO_SLOT", "/home/wrysk/.claude/jobs/56b379dc/tmp/cargo-slot.sh")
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
GRAZERS = ("frondgrazer", "loftstrider")
WINDOWS = ((0, 12), (12, 24), (24, 60))
# Food::ALL order in the resolved fauna.founders[].yield_by_food array.
FOODS = ("litter", "cap_tissue", "carrion", "foliage", "film", "nectar", "fruit", "larva")
ARRIVAL_RESERVE = 0.05  # Below the founding wake threshold's reserve fraction.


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
    inputs = out / "inputs"
    inputs.mkdir()
    for src in (HERE, HERE.with_name("vitals_summary.py"), ROOT / "scripts/run-study.py"):
        shutil.copy2(src, inputs / src.name)
    for name, source in bins.items():
        # Keep remote staging small while leaving the cached debug binaries intact.
        subprocess.run(["objcopy", "--strip-debug", source, inputs / name], check=True)
    files = {str(p): "{job}/inputs/" + p.name for p in inputs.iterdir()}
    files[str(config)] = "{job}/inputs/source/" + args.preset
    run = dict(kind="command", name=f"rate-probe-{commit[:9]}", cwd="{out}", out=str(out / "lab"),
               files=files, threads=args.parallel * args.threads, mem_gb=1 + args.parallel, est_h=0.12,
               env={"CUBARIUM_WATER_GPU": "off", "PYTHONDONTWRITEBYTECODE": "1"},
               argv=["python3", "-B", str(inputs / HERE.name), "worker", "{out}", str(config), args.preset,
                     str(inputs / "voxel_census"), str(inputs / "light_probe"), commit,
                     str(args.seed), str(args.minutes), str(args.parallel), str(args.threads),
                     str(args.grow_minutes), json.dumps(args.set), str(int(args.grazers_only))])
    spec = out / "spec.json"
    spec.write_text(json.dumps(run, indent=2))
    subprocess.run([LAB, "submit", spec], check=True)
    print(f"TSV {out}/lab/run/rates.tsv\nPrinted table {out}/lab/run/stdout.log")


def simulate(binary, folder, slot, threads, args):
    folder.mkdir(parents=True, exist_ok=True)
    launcher = HERE.with_name("run-study.py") if HERE.parent.name == "inputs" else ROOT / "scripts/run-study.py"
    cmd = [sys.executable, launcher, "--slot", str(slot), "--",
           binary, *args, f"threads={threads}"]
    started = time.monotonic()
    with (folder / "census.csv").open("w") as data, (folder / "stderr.log").open("w") as err:
        subprocess.run(cmd, cwd=folder, stdout=data, stderr=err, check=True)
    return time.monotonic() - started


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


def window_spec(keep, minutes):
    if len(keep) == 1 and keep[0] in GRAZERS:
        return tuple((begin, end) for begin, end in WINDOWS + ((0, 24),) if end <= minutes)
    return ()


def drift_prefixes(folder, start, ends, vitals):
    prefixes = {0: dict.fromkeys(vitals, 0.0)}
    for end in ends:
        path = folder / f"drift-{end}.json"
        report = json.loads(path.read_text())
        if (report["clipped"] or report["from_minute"] != start
                or report["to_minute"] != start + end):
            raise ValueError(f"{path}: expected complete drift from {start} to {start + end}")
        lineages = {row["lineage"]: row for row in report["lineages"]}
        prefixes[end] = {}
        for name, rows in vitals.items():
            ledger = lineages[KEY[name]]
            # Prefix replays must match the main scene's spending through their endpoint.
            for drift_key, vitals_key in (("upkeep", "upkeep_organic"), ("motor", "motor_organic")):
                total = sum(float(row[vitals_key]) for row in rows[1:end + 1])
                if not math.isclose(total, ledger[drift_key], rel_tol=1e-9, abs_tol=1e-9):
                    raise ValueError(f"{path}: {name} {drift_key} differs from the scene vitals")
            prefixes[end][name] = ledger["assimilated"]
    return prefixes


def interval_rates(rows, assimilated):
    # Row zero is a boundary snapshot. Each later row accounts for the minute ending there.
    interval = rows[1:]
    minutes = len(interval)
    swallowed, upkeep, motor = (sum(float(r[k]) for r in interval)
                                for k in ("intake_organic", "upkeep_organic", "motor_organic"))
    body_s = sum(float(r["body_s"]) for r in interval)
    awake_s = sum(float(r["awake_body_s"]) for r in interval)
    spend = upkeep + motor
    reason = ""
    if not assimilated:
        if swallowed:
            reason = "food swallowed but none assimilated"
        elif not body_s:
            reason = "no active bodies"
        elif not awake_s:
            reason = "asleep"
        elif not any(int(r["eating_n"]) or int(r["emergency_n"]) for r in rows):
            reason = "never observed hungry"
        else:
            reason = "no food taken while hungry"
    ratio = assimilated / spend if assimilated and spend else None
    flag = "NO READING" if reason else "NO SPEND" if ratio is None else "LOW" if ratio < 1 else ""
    return dict(digested_intake=assimilated / minutes, swallowed_intake=swallowed / minutes,
                upkeep=upkeep / minutes, move_cost=motor / minutes, net=(assimilated - spend) / minutes,
                digested_ratio=ratio, swallowed_ratio=swallowed / spend if spend else None,
                body_minutes=body_s / 60, feed=weighted(interval, "feeding_share", "awake_body_s"),
                moving=weighted(interval, "moving_share", "awake_body_s"),
                asleep=1 - awake_s / body_s if body_s else None,
                stomach=weighted(interval, "stomach_fill_mean"),
                hunting=weighted(interval, "hunting_share", "awake_body_s"),
                flag=flag, no_reading_reason=reason)


def hunt_reading(census, hunter, prey, minutes):
    first, last = census[0], census[-1]
    key = KEY[hunter]
    kills_col = f"kills_{key}_{KEY[prey]}"
    count = int(last[kills_col]) - int(first[kills_col])
    first_kill = next((int(r["sim_min"]) - int(first["sim_min"]) for r in census[1:]
                       if int(r[kills_col]) > int(first[kills_col])), None)
    eaten = float(last["carrion_eaten_" + key]) - float(first["carrion_eaten_" + key])
    left = float(last["carrion"])
    left_at_kill = (float(last["hound_kills_left_organic"]) - float(first["hound_kills_left_organic"])
                    if hunter == PACK else None)
    return dict(kills=count, kills_h=count * 60 / minutes, first_kill_min=first_kill,
                strikes=int(last["strikes_" + key]) - int(first["strikes_" + key]),
                hits=int(last["hits_" + key]) - int(first["hits_" + key]),
                carrion_eaten_kg=eaten, carrion_left_kg=left, left_at_kill_kg=left_at_kill,
                eaten_per_kill_kg=eaten / count if count else None,
                left_per_kill_kg=left / count if count else None)


def summarize(folder, scene, keep, start, minutes, founders):
    census = census_rows(folder)
    validate(census, keep, start, minutes)
    vitals = read_csv(folder / "vitals/vitals.csv", ["minute", "lineage", "intake_organic", "upkeep_organic", "motor_organic"])
    by_name = {name: [r for r in vitals if r["lineage"] == KEY[name]] for name in keep}
    for name, rows in by_name.items():
        if [float(r["minute"]) for r in rows] != list(range(start, start + minutes + 1)):
            raise ValueError(f"incomplete vitals for {name}")
    windows = window_spec(keep, minutes)
    prefixes = drift_prefixes(folder, start, {minutes, *(end for _, end in windows)}, by_name)
    result = []
    for name in keep:
        key = KEY[name]
        rows = by_name[name]
        first, last = rows[0], rows[-1]
        rates = interval_rates(rows, prefixes[minutes][name])
        founder = founders[name]
        yields_by_food = dict(zip(FOODS, founder["yield_by_food"], strict=True))
        yields = {yields_by_food[food] for food in founder["diet"]}
        one_yield = next(iter(yields)) if len(yields) == 1 else None
        reserve_start = number(first, "fullness_p50")
        stomach_start = number(first, "stomach_fill_mean")
        if int(first["n"]) and (reserve_start is None or reserve_start > 0.1 or stomach_start != 0):
            raise ValueError(f"{name} did not start hungry: reserve {reserve_start}, stomach {stomach_start}")
        end_reserve = number(last, "fullness_p50")
        # Median fractional fullness times the endpoint's mean body capacity.
        typical = (end_reserve * float(census[-1]["body_" + key]) * founder["core"]["reserve_cap"]
                   if end_reserve is not None else None)
        net = rates["net"]
        empty = (typical * (rates["body_minutes"] / minutes) / -net
                 if net < 0 and typical is not None and rates["digested_ratio"] is not None else None)
        data = dict(scene=scene, lineage=name, start_n=int(first["n"]), end_n=int(last["n"]),
                    **rates, swallowed_break_even=1 / one_yield if one_yield else None,
                    reserve_start=reserve_start, stomach_start=stomach_start,
                    reserve_end=end_reserve, empty_min_est=empty,
                    stock_start=stock(census[0], name), stock_end=stock(census[-1], name),
                    eggs_start=int(census[0]["eggs_" + key]),
                    standing_foliage_start=float(census[0]["standing_foliage"]),
                    standing_foliage_end=float(census[-1]["standing_foliage"]))
        for begin, end in WINDOWS + ((0, 24),):
            window = (interval_rates(rows[begin:end + 1], prefixes[end][name] - prefixes[begin][name])
                      if (begin, end) in windows else {})
            for metric in ("digested_ratio", "swallowed_ratio", "flag", "no_reading_reason"):
                data[f"{metric}_{begin}_{end}"] = window.get(metric)
        if len(keep) == 2 and name == keep[0]:
            data.update(hunt_reading(census, name, keep[1], minutes))
        result.append(data)
    return result


def display(v):
    return "-" if v is None else f"{v:.3g}"


def diagnosis(r, grown=None):
    a, b = r["stock_start"], r["stock_end"]
    evidence = (f"food kg {display(a)} to {display(b)}, feeding {display(r['feed'])}, "
                f"moving {display(r['moving'])}, asleep {display(r['asleep'])}, stomach {display(r['stomach'])}")
    if r.get("kills") == 0 and r["lineage"] in (PACK, "lanternjaw") and not b:
        limit = "finding and catching prey"
    elif (grown and grown["digested_ratio"] is not None and grown["digested_ratio"] >= 1 and b
          and a is not None and grown["stock_start"] is not None and grown["stock_start"] > a):
        limit = "finding and biting on founding food"
        evidence += (f", grown food {display(grown['stock_start'])} kg gives "
                     f"digested/spend {display(grown['digested_ratio'])}")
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
        fields = dict.fromkeys(key for row in rows for key in row)
        writer = csv.DictWriter(stream, fields, delimiter="\t")
        writer.writeheader()
        writer.writerows(rows)
    path.with_suffix(".part").replace(path)
    print("Rates are kg per lineage per world minute. Feed and move are shares of awake time.")
    print("Sleep includes rest. Gut and median reserve are fractions of capacity. Empty is minutes from the endpoint.")
    print("Digested/spend breaks even at 1. Swallowed break-even is nominal at the resolved yield.")
    print("Lineage          Scene                    digested   up  move   net  digested_ratio  "
          "swallowed_ratio  swallowed_break_even  feed  move sleep   gut    R0    R1 empty")
    for r in rows:
        rates = [display(r[k]) for k in ("digested_intake", "upkeep", "move_cost", "net")]
        ratios = [display(r[k]) for k in ("digested_ratio", "swallowed_ratio", "swallowed_break_even")]
        state = [display(r[k]) for k in ("feed", "moving", "asleep", "stomach", "reserve_start",
                                         "reserve_end", "empty_min_est")]
        digested, swallowed, break_even = ratios
        status = "no reading (" + r["no_reading_reason"] + ")" if r["no_reading_reason"] else r["flag"]
        print(f"{r['lineage']:16} {r['scene']:24} {rates[0]:>8} "
              + " ".join(f"{c:>5}" for c in rates[1:])
              + f" {digested:>15} {swallowed:>16} {break_even:>21} "
              + " ".join(f"{c:>5}" for c in state) + " " + status)
    print("Digested/spend by minutes since arrival (! = under 1)")
    for r in rows:
        if r["lineage"] in GRAZERS and r["scene"] in ("fresh", "grown"):
            readings = []
            for begin, end in WINDOWS:
                suffix = f"{begin}_{end}"
                reason = r["no_reading_reason_" + suffix]
                value = f"no reading ({reason})" if reason else display(r["digested_ratio_" + suffix])
                flag = "!" if r["flag_" + suffix] == "LOW" else ""
                readings.append(f"{begin}-{end} {value}{flag}")
            print(f"{r['lineage']} {r['scene']}: " + ", ".join(readings))
    for r in rows:
        if r["limit"]:
            print(f"{r['lineage']} {r['scene']}: {r['limit']}")
        if "kills" in r:
            left = "" if r["left_at_kill_kg"] is None else f", {display(r['left_at_kill_kg'])} kg left at the kill site"
            first = f"first kill by minute {r['first_kill_min']}" if r["kills"] else f"no kill in {r['minutes']} min"
            print(f"{r['lineage']} {r['scene']}: {first}, {display(r['kills_h'])} kills/h, "
                  f"digested/spend {display(r['digested_ratio'])}, "
                  f"{r['hits']}/{r['strikes']} hits/strikes, hunting share {display(r['hunting'])}, "
                  f"{display(r['carrion_eaten_kg'])} kg eaten, {display(r['carrion_left_kg'])} kg on ground at end{left}; "
                  f"scene kg/kill eaten {display(r['eaten_per_kill_kg'])}, on ground {display(r['left_per_kill_kg'])}")


def worker(out, config, preset, census, founder, commit, seed, minutes, parallel, threads,
           grow_minutes=60, overrides="[]", grazers_only=0):
    out = Path(out)
    os.environ["TMPDIR"] = str(out)
    seed, minutes, parallel, threads = map(int, (seed, minutes, parallel, threads))
    grow_minutes = int(grow_minutes)
    grazer_run = bool(int(grazers_only))
    user_sets = ["set=" + setting for setting in json.loads(overrides)]
    # A loaded world keeps its saved world config and refuses world.* beside load=. Every scene
    # starts from saves founded with the world settings, so its derived rates already carry them.
    load_sets = [s for s in user_sets if not s.startswith("set=world.")]
    start_time = time.monotonic()

    def founding(item):
        slot, (kind, sets) = item
        target = out / kind
        simulate(founder, target, slot, threads,
                 [f"config={config}", f"seed={seed}", "minutes=0", f"save={target}/start",
                  f"set=fauna.founding.arrival_reserve={ARRIVAL_RESERVE}", "set=fauna.founding.arrival_stomach=0",
                  # The probe measures rates on the founding roster at minute 0, not arrival by capacity.
                  "set=fauna.founding.arrival.mode=at_founding",
                  *user_sets, *["set=" + s for s in sets]])

    with ThreadPoolExecutor(parallel) as pool:
        variants = {"bodies": VARIANTS["bodies"]} if grazer_run else VARIANTS
        list(pool.map(founding, enumerate(variants.items())))
    base = out / "bodies/start"
    for variant in variants.keys() - {"bodies"}:
        for part in ("world.bin", "flora.bin"):
            if not filecmp.cmp(base / part, out / variant / "start" / part, shallow=False):
                raise ValueError(f"{variant} founders drew a different {part}")
    grown = out / "plants/start"

    def grow():
        folder = grown.parent
        elapsed = simulate(census, folder, 0, threads, [str(grow_minutes / 60), f"load={base}", thin(folder, ()), f"save={grown}", *load_sets])
        validate(census_rows(folder), (), 0, grow_minutes)
        return elapsed

    def scene(item):
        slot, (age, keep) = item
        label = age if len(keep) == 1 else "+".join(keep)
        folder = out / age / "-".join(keep)
        variant = "larvae" if "bellwing" in keep else "eggs" if "lanternjaw" in keep else "bodies"
        source = out / variant / "start"
        start = grow_minutes if age == "grown" else 0
        duration = 60 if keep == PAIRS[0] or (len(keep) == 1 and keep[0] in GRAZERS) else minutes
        fork = folder / "start"
        fork.mkdir(parents=True)
        for part in ("world.bin", "flora.bin", "minute", "fauna.bin"):
            origin = source if part == "fauna.bin" else grown if start else base
            # Lab may mirror the whole run from another host.
            (fork / part).symlink_to(os.path.relpath(origin / part, fork))
        params = folder / "params.toml"
        scene_args = [f"load={fork}", thin(folder, keep), *load_sets]
        elapsed = simulate(census, folder, slot + 1, threads,
                           [str(duration / 60), *scene_args, f"vitals={folder}/vitals", f"params={params}",
                            f"drift={start}:{start + duration}", f"drift_out={folder}/drift-{duration}.json"])
        # Census exposes one drift interval per invocation. Replay only the shorter prefixes
        # from the same fork, then subtract their totals to get each disjoint window.
        for end in sorted({end for _, end in window_spec(keep, duration)} - {duration}):
            elapsed += simulate(census, folder / f"prefix-{end}", slot + 1, threads,
                                [str(end / 60), *scene_args, f"drift={start}:{start + end}",
                                 f"drift_out={folder}/drift-{end}.json"])
        meta = json.loads((folder / "vitals/meta.json").read_text())
        if not commit.startswith(meta["git_commit"]):
            raise ValueError(f"census version {meta['git_commit']} differs from {commit}")
        founders = tomllib.loads(params.read_text())["fauna"]["founders"]
        readings = summarize(folder, label, keep, start, duration, dict(zip(NAMES, founders, strict=True)))
        for row in readings:
            row.update(commit=commit, preset=preset, seed=seed, minutes=duration)
        return readings, elapsed

    order = GRAZERS if grazer_run else GRAZERS + tuple(n for n in NAMES if n not in GRAZERS)
    with ThreadPoolExecutor(parallel) as pool:
        growth = pool.submit(grow)
        fresh = [("fresh", (n,)) for n in order]
        if not grazer_run:
            fresh = [("pair", PAIRS[0])] + fresh + [("pair", p) for p in PAIRS[1:]]
        futures = [pool.submit(scene, item) for item in enumerate(fresh)]
        growth_seconds = growth.result()
        futures += [pool.submit(scene, (i, ("grown", (n,)))) for i, n in enumerate(order)]
        results = [future.result() for future in futures]
    rows = [row for readings, _ in results for row in readings]
    rows.sort(key=lambda r: (r["scene"] not in ("fresh", "grown"), r["scene"], NAMES.index(r["lineage"])))
    write_table(out, rows)
    print(f"One shared plant growth took {growth_seconds:.1f} s. "
          f"Slowest grown scene took {max(elapsed for _, elapsed in results[len(fresh):]):.1f} s.")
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
        parser.add_argument("--parallel", type=int, choices=range(1, 17), default=16)
        parser.add_argument("--threads", type=int, choices=range(1, 4), default=1)
        parser.add_argument("--grow-minutes", type=int, choices=range(1, 241), metavar="1..240", default=60)
        parser.add_argument("--set", action="append", default=[], metavar="KEY=VALUE",
                            help="override a flora, fauna or world parameter (repeatable). "
                                 "World settings apply at founding and carry into every scene.")
        parser.add_argument("--grazers-only", action="store_true", help="measure only the two solitary grazer lineages")
        submit(parser.parse_args())
