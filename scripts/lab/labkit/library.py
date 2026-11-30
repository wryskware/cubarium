"""The saved-start library: grown saves of main that ecology A/Bs fork from (FORK-LIB).

Wrysk, 2026-10-28 ("go with A"): ecology checks start both arms from the same grown save of
main and read the first 1-3 h; the overnight soak of main after merging refreshes the saves.
Design: design/7_Research/run-speed-opus-2026-10-28.md §2 A.

Layout (one generation per soak or import; `current` names the newest):

    runs/checkpoints/library/<name>/
      current -> <generation>
      <generation>/
        library.json          the manifest: commit, config, expanded-config hash, saves, refusals
        expanded.toml         the grown commit's fresh resolved parameters (params= dump)
        s<seed>/m<minute>/    world.bin flora.bin fauna.bin minute, and save.json (that save's manifest)

Only saves whose run passed the staged liveness check through their minute are listed
(`verdict`). `select` gives an ab job one save per (seed, age); `fork_plan` works out each
arm's `set=` lines (the code-default trap) and proves them by probe; `identity` is the
minute 2-5 tripwire. Stdlib only.
"""

import csv
import datetime
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess
import tomllib

REPO = Path(__file__).resolve().parents[3]
# Census columns that are the world's state at a minute (identical on a load's first row).
STATE_PREFIXES = ("stands_", "animals_", "founders_")
# World settings supported by voxel_census beside load=. Only the backend may differ by arm.
WORLD_LOAD_ARGS = {"world.water_sleep.enabled": "water_sleep", "world.free_flow_deadband": "water_deadband",
                   "world.water_backend": "water_backend"}
ARM_WORLD_KEYS = {"world.water_backend"}


class LibraryError(ValueError):
    pass


def main_checkout(repo=REPO):
    """The main checkout of `repo` (a worktree's runs/ live in the main checkout)."""
    try:
        common = subprocess.check_output(["git", "-C", str(repo), "rev-parse", "--path-format=absolute",
                                          "--git-common-dir"], text=True, stderr=subprocess.DEVNULL, timeout=5).strip()
        return Path(common).parent
    except (OSError, subprocess.SubprocessError):
        return Path(repo)


def default_root(repo=REPO):
    return Path(os.environ.get("LAB_LIBRARY_ROOT") or main_checkout(repo) / "runs/checkpoints/library")


def default_name(config_path):
    return Path(config_path).stem


def resolve(path):
    """A library directory or one of its generations -> the concrete generation (pinned)."""
    path = Path(path)
    if (path / "current").exists():
        path = path / "current"
    path = path.resolve(strict=True)
    if not (path / "library.json").is_file():
        raise LibraryError(f"{path} is not a library generation (no library.json)")
    return path


def read(path):
    generation = resolve(path)
    return generation, json.loads((generation / "library.json").read_text())


def select(manifest, generation, seeds, ages, tolerance_min=10):
    """One listed save per (seed, age): the save of that seed whose minute is nearest the age.

    Returns {unit: save} with unit "<seed>a<age>", each save's dir made absolute."""
    chosen, missing = {}, []
    for seed in seeds:
        for age in ages:
            candidates = [s for s in manifest["saves"] if str(s["seed"]) == str(seed)]
            best = min(candidates, key=lambda s: abs(s["minute"] - age), default=None)
            if best is None or abs(best["minute"] - age) > tolerance_min:
                missing.append(f"seed {seed} age {age}")
                continue
            save = dict(best, age=age, dir=str(generation / best["dir"]))
            if not (Path(save["dir"]) / "minute").is_file():
                raise LibraryError(f"library save missing on disk: {save['dir']}")
            twin = next((u for u, s in chosen.items() if s["dir"] == save["dir"]), None)
            if twin is not None:
                # Two age units on one world would count one world twice.
                raise LibraryError(f"ages {chosen[twin]['age']} and {age} both map to seed {seed}'s m{best['minute']} "
                                   f"save; drop one or narrow tolerance_min")
            chosen[f"{seed}a{age}"] = save
    if missing:
        listed = sorted({(s["seed"], s["minute"]) for s in manifest["saves"]})
        raise LibraryError(f"library {generation} has no passing save within {tolerance_min} min for "
                           f"{', '.join(missing)}; it lists (seed, minute) {listed}")
    return chosen


# ---- liveness, census rows

def status_fields(run):
    """run/status as a dict (minute, state, check...); {} when absent."""
    try:
        line = (Path(run) / "status").read_text().strip()
    except OSError:
        return {}
    fields, _, check = line.partition(" check=")
    result = dict(item.split("=", 1) for item in fields.split() if "=" in item)
    result["check"] = check
    return result


def verdict(runs, minute):
    """The staged liveness verdict at `minute` over a save's run lineage (founding first).

    Pass: every run's first liveness check passed (a check failure ends the run FAILED) and the
    run holding the minute went past it or ended done at it, never failing at or before it:
    every boundary check up to the minute passed. Returns (passed, reason)."""
    for run in runs:
        status = status_fields(run)
        if not status:
            return False, f"no status in {run}"
        at = int(status.get("minute", -1))
        if (Path(run) / "FAILED").is_file() or status.get("state") == "failed":
            # A later failure leaves the earlier boundaries passed; the first check ends before any age.
            if at <= minute:
                return False, f"{run}: failed at m{at}: {status.get('check', '')[:300]}"
        elif not re.match(r"check m\d+-\d+ ok", status.get("check", "")):
            return False, f"{run}: no passed liveness check ({status.get('check', '')[:200]})"
    last = status_fields(runs[-1])
    if int(last.get("minute", -1)) < minute:
        return False, f"{runs[-1]} ended at m{last.get('minute')} before m{minute}"
    return True, (last.get("check") or "")[:400]


def census_row(path, minute):
    with open(path, newline="") as stream:
        for row in csv.DictReader(stream):
            if row.get("sim_min") == str(minute):
                return row
    return None


def first_census_row(path, minute):
    """A fork run's first census row, if it is at `minute`: a load's first row is the save's own
    state, so a run whose first row is elsewhere (it founded fresh, or loaded another minute) has
    none, even if a later row happens to match."""
    with open(path, newline="") as stream:
        for row in csv.DictReader(stream):
            return row if row.get("sim_min") == str(minute) else None
    return None


def state_columns(row):
    return {k: v for k, v in row.items() if k and k.startswith(STATE_PREFIXES)}


# ---- publishing a generation

def publish(root, name, generation, sources, ages, commit, config_path, config_sha256, expanded,
            source_note, tolerance_min=10, make_current=True):
    """Copy the saves of `sources` nearest each age into a new library generation.

    sources: [dict(seed, runs=[run dirs, founding first], census=census.csv of the last run)].
    Saves are reflink copies; a failing save is listed under `refused`, never under `saves`."""
    root = Path(root) / name
    target = root / generation
    if target.exists():
        raise LibraryError(f"library generation exists: {target}")
    staging = root / f".{generation}.partial"
    if staging.exists():
        shutil.rmtree(staging)
    staging.mkdir(parents=True)
    shutil.copyfile(expanded, staging / "expanded.toml")
    expanded_sha = sha256(staging / "expanded.toml")
    saves, refused = [], []
    for source in sources:
        seed, runs = source["seed"], [Path(r) for r in source["runs"]]
        checkpoints = sorted((runs[-1] / "ckpt").glob("m[0-9][0-9][0-9][0-9][0-9][0-9]"))
        for age in ages:
            best = min(checkpoints, key=lambda p: abs(int(p.name[1:]) - age), default=None)
            if best is None or abs(int(best.name[1:]) - age) > tolerance_min:
                refused.append(dict(seed=seed, age=age, reason=f"no checkpoint within {tolerance_min} min"))
                continue
            minute = int(best.name[1:])
            if not all((best / f).is_file() for f in ("world.bin", "flora.bin", "fauna.bin", "minute")):
                refused.append(dict(seed=seed, age=age, minute=minute, reason=f"incomplete checkpoint {best}"))
                continue
            passed, why = verdict(runs, minute)
            row = census_row(source["census"], minute) if Path(source["census"]).is_file() else None
            if passed and row is None:
                passed, why = False, f"no census row at m{minute} in {source['census']}"
            if not passed:
                refused.append(dict(seed=seed, age=age, minute=minute, reason=why))
                continue
            rel = f"s{seed}/m{minute:06d}"
            (staging / rel).mkdir(parents=True)
            for file in sorted(f for f in best.iterdir() if f.is_file()):  # the checkpoint as saved
                subprocess.run(["cp", "--reflink=auto", str(file), str(staging / rel / file.name)], check=True)
            save = dict(seed=seed, age=age, minute=minute, dir=rel, commit=commit,
                        expanded_config_sha256=expanded_sha, verdict="pass", check=why, source=str(best),
                        state=state_columns(row))
            (staging / rel / "save.json").write_text(json.dumps(save, indent=1) + "\n")
            saves.append(save)
    manifest = dict(name=name, generation=generation, commit=commit, config_path=str(config_path),
                    config_sha256=config_sha256, expanded_config_sha256=expanded_sha, ages=list(ages),
                    created=datetime.datetime.now().isoformat(timespec="seconds"), source=source_note,
                    saves=saves, refused=refused)
    (staging / "library.json").write_text(json.dumps(manifest, indent=1) + "\n")
    staging.rename(target)
    if make_current and saves:
        link = root / ".current.tmp"
        if link.is_symlink() or link.exists():
            link.unlink()
        link.symlink_to(generation)
        link.replace(root / "current")
    return target, manifest


def listing(root):
    """Text for `lab library`: every library, its generations, and each generation's saves."""
    root = Path(root)
    lines = []
    if not root.is_dir():
        return f"no library under {root}\n"
    for library in sorted(p for p in root.iterdir() if p.is_dir() and not p.name.startswith(".")):
        current = os.readlink(library / "current") if (library / "current").is_symlink() else None
        lines.append(f"{library.name}  ({library})")
        for generation in sorted(p for p in library.iterdir() if p.is_dir() and not p.is_symlink()
                                 and not p.name.startswith(".")):
            try:
                manifest = json.loads((generation / "library.json").read_text())
            except (OSError, ValueError):
                continue
            mark = "*" if generation.name == current else " "
            by_age = {}
            for save in manifest["saves"]:
                by_age.setdefault(save["age"], []).append(f"s{save['seed']}@m{save['minute']}")
            lines.append(f" {mark} {generation.name}  commit {manifest['commit'][:8]}  config {manifest['config_path']}"
                         f"  expanded {manifest['expanded_config_sha256'][:12]}  {len(manifest['saves'])} saves,"
                         f" {len(manifest['refused'])} refused")
            for age in sorted(by_age):
                lines.append(f"     age {age}: {' '.join(by_age[age])}")
            for refusal in manifest["refused"]:
                lines.append(f"     refused s{refusal['seed']} age {refusal['age']}: {refusal['reason'][:120]}")
    return "\n".join(lines) + "\n"


# ---- forking: the code-default trap

def sha256(path):
    import hashlib
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def literal(value):
    """A resolved value as a set= right-hand side (TOML, as registry::parse_set reads it)."""
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, float):
        if not math.isfinite(value):
            raise LibraryError(f"cannot set a non-finite value {value!r}")
        return repr(value)
    if isinstance(value, int):
        return str(value)
    if isinstance(value, str):
        return json.dumps(value)
    if isinstance(value, list):
        return "[" + ", ".join(literal(v) for v in value) + "]"
    if isinstance(value, dict):
        return "{" + ", ".join(f"{json.dumps(k)} = {literal(v)}" for k, v in value.items()) + "}"
    raise LibraryError(f"cannot write {value!r} as a set= value")


def same(a, b, rel=1e-12):
    if isinstance(a, float) and isinstance(b, (int, float)) and not isinstance(b, bool) \
            or isinstance(b, float) and isinstance(a, (int, float)) and not isinstance(a, bool):
        return a == b or abs(a - b) <= rel * max(abs(a), abs(b))
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(same(x, y, rel) for x, y in zip(a, b))
    return a == b


def world_check(fresh, library_fresh):
    """World config: arms vs each other, and each arm vs the world the library grew under.

    fresh: {arm: flattened fresh values}, baseline first. library_fresh: the library's own
    fresh dump, flattened. A key the library's dump lacks is newer than the library, and a
    load fills it from the arm binary's default, as a fresh run would. Likewise a key only one
    arm's dump has is a knob newer than the other arm's binary: the save lacks it, so that arm's
    load takes its own default, and the pair compares exactly that (a new world knob's A/B).
    Returns {arm: load arguments}; raises LibraryError for a world they cannot match."""
    names = list(fresh)
    world = {n: {k: v for k, v in values.items() if k.startswith("world.")} for n, values in fresh.items()}
    # Binaries before GPU-WATER-DEFAULT omit a CPU backend from the world config; since then
    # every dump names it. An absent backend (an older binary's CPU) must still override a GPU
    # save when another arm or the library names the backend.
    if any("world.water_backend" in v for v in [*world.values(), library_fresh]):
        for values in world.values():
            values.setdefault("world.water_backend", "cpu")
    base = world[names[0]]
    for name in names[1:]:
        changed = sorted(k for k in base.keys() & world[name].keys() if not same(base[k], world[name][k]))
        # A one-arm key the library's save already holds would load as the saved value, not the arm's.
        changed += sorted(k for k in world[name].keys() ^ base.keys()
                          if k in library_fresh and not same(library_fresh[k], {**base, **world[name]}[k]))
        changed = [k for k in changed if k not in ARM_WORLD_KEYS]
        if changed:
            raise LibraryError(f"arms {names[0]}/{name} differ in world config ({', '.join(changed[:8])}"
                               f"{' ...' if len(changed) > 8 else ''}): a save fixes the world (set=world.* is "
                               "refused beside load=): found fresh for this question (drop start_library)")
    drift = sorted(k for k, v in library_fresh.items() if k.startswith("world.") and k in base and not same(v, base[k]))
    stuck = [k for k in drift if k not in WORLD_LOAD_ARGS]
    if stuck:
        raise LibraryError("library needs a regrow: main's world config has moved since it grew ("
                           + ", ".join(f"{k}: {library_fresh[k]!r} -> {base[k]!r}" for k in stuck[:8])
                           + "); a loaded world keeps its saved world config")
    per_arm = {}
    for name, values in world.items():
        args = []
        for key in drift:
            if key in ARM_WORLD_KEYS:
                continue
            value = values.get(key, base[key])
            args.append(f"{WORLD_LOAD_ARGS[key]}={('on' if value else 'off') if isinstance(value, bool) else literal(value)}")
        if "world.water_backend" in values:
            backend = values["world.water_backend"]
            if backend not in ("cpu", "gpu"):
                raise LibraryError(f"arm {name}: water_backend must be cpu or gpu")
            args.append(f"water_backend={backend}")
        per_arm[name] = args
    return per_arm


def sets_for(fresh, loaded):
    """set= lines that put a loaded save's plant and animal config at the arm's fresh resolution."""
    lines = []
    for key in sorted(fresh.keys() | loaded.keys()):
        if not key.startswith(("flora.", "fauna.")):
            continue
        if key not in fresh:
            raise LibraryError(f"{key} is in the loaded save's config but not in the arm's fresh resolution")
        if key not in loaded or not same(fresh[key], loaded[key], rel=0):
            lines.append(f"set={key}={literal(fresh[key])}")
    return lines


def mismatches(expected, actual, prefixes=("flora.", "fauna."), keys=()):
    wanted = [k for k in expected.keys() | actual.keys() if k.startswith(prefixes) or k in keys]
    return sorted(k for k in wanted if not same(expected.get(k, "<absent>"), actual.get(k, "<absent>")))


def loaded_line(text):
    """The census's `loaded PATH at minute M: ...` line -> (path, minute) or None."""
    for line in text.splitlines():
        if line.startswith("loaded ") and " at minute " in line:
            path, _, rest = line[len("loaded "):].rpartition(" at minute ")
            try:
                return path, int(rest.split(":", 1)[0])
            except ValueError:
                return None
    return None


def identity(run_root, arm_name, arm, save, expected_values, resolved_values, unit):
    """The minute 2-5 tripwire for one fork run: it loaded `save`, ran `arm`'s binary and config.

    Returns a list of problems (empty: the run is who it says it is)."""
    root = Path(run_root)
    problems = []
    try:
        err = (root / "err.log").read_text(errors="replace")
    except OSError:
        err = ""
    loaded = loaded_line(err)
    staged = f"/library/{arm_name}/{unit}"
    if loaded is None:
        problems.append("no `loaded ... at minute` line in err.log")
    else:
        path, minute = loaded
        if path.rstrip("/") != save["dir"].rstrip("/") and not path.rstrip("/").endswith(staged):
            problems.append(f"loaded {path}, not the library save {save['dir']}")
        if minute != save["minute"]:
            problems.append(f"loaded minute {minute}, the save is m{save['minute']}")
    row = first_census_row(root / "census.csv", save["minute"]) if (root / "census.csv").is_file() else None
    if row is None:
        problems.append(f"the first census row is not at the save's minute m{save['minute']}")
    else:
        state = state_columns(row)
        wrong = sorted(k for k in save.get("state", {}) if state.get(k) != save["state"][k])
        if wrong:
            problems.append("first row is not the save's state: " + ", ".join(
                f"{k} {state.get(k)} vs {save['state'][k]}" for k in wrong[:6]))
    try:
        binary = (root / "run/args").read_text().splitlines()[0]
    except (OSError, IndexError):
        binary = ""
    if not (binary == arm.get("binary") or arm["commit"] in binary or binary.endswith(f"/inputs/{arm_name}/binary")):
        problems.append(f"ran binary {binary or '?'}, not arm {arm_name}'s ({arm['commit'][:8]})")
    params = root / "params.toml"
    if not params.is_file():
        problems.append("no params.toml (the run's resolved parameters)")
    else:
        actual = resolved_values(tomllib.loads(params.read_text()))
        wrong = mismatches(expected_values, actual, keys=WORLD_LOAD_ARGS)
        if wrong:
            problems.append(f"resolved parameters differ from the arm's ({len(wrong)} keys: {', '.join(wrong[:6])})")
    return problems
