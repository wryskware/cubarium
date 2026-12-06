"""ab: guarded main-versus-branch effect check, on scripts/studies/ab.py's own guards.

    kind = "ab"
    config_path = "config/desktop/terrarium-wide.toml"
    expect = ["fauna.founders.frondgrazer.core.reproduction.birth_interval_s"]
    expect_metric = ["founders_frondgrazer", "fauna_births"]
    seeds = "1-4"       hours = 2       threads = 1      early_minute = 20
    preflight_only = false              est_h = 1.0  # optional wall estimate per run
    [arms.main]                         # first arm is the baseline
    tree = "/home/wrysk/wryskware/cubarium"
    commit = "HEAD"                     # omitted / "working": the working tree (dirty: snapshot)
    [arms.branch]
    tree = ".claude/worktrees/x"
    bin = "runs/bins/voxel_census.8dd1f576"   # optional; needs commit; else built and cached
    commit = "8dd1f576"

Each arm is pinned to an exact commit at submit. Arms without `bin` get a cached build of
that commit (binary:<commit>:<arch>:voxel_census). Preflight reuses ab.py: configs only
from the arm's own tree at its commit, the resolved expand=/params= diff, --expect keys,
identical-arm refusal. The early stage runs every seed to early_minute; ab.py's early_read
is the identical-results tripwire; continuations load only their own checkpoints.

**Forks from the saved-start library** (FORK-LIB, Wrysk 2026-10-28 "go with A"; labkit/library.py):

    start_library = { ages = [240, 720] }   # optional: path = DIR, tolerance_min = 10
    hours = 3                               # the fork window, from each save's minute

Every (arm, seed, age) loads the same listed save of the library (runs/checkpoints/library/
<config stem>/current unless `path` names one; the generation is pinned at submit). A unit is
"<seed>a<age>". Preflight probes each save with each arm's binary: a refused save aborts with
"library needs a regrow"; each arm then gets the set= lines that take the save's plant and
animal config to the arm's own fresh resolution (a code default the tip changed would otherwise
run main's saved value), proved by a second probe. Only world.water_backend may differ
between arms; other world differences are refused (found fresh). Main's world drift is
refused too, except the water settings a load can set (water_sleep=, water_deadband=,
water_backend=). GPU water (the default since GPU-WATER-DEFAULT) runs only on an arm that
declares gpu = "5090"; its tasks share that lane with a 1 GiB budget and explicit device
selection. Off the lane labd steps the water on the CPU, so when the arms' backends differ, or
one GPU arm takes the lane, every GPU arm must declare it. Preflight probes disable GPU use.
The early stage (early_minute, default 5) ends in the identity tripwire: each run loaded its save (path, minute, the first row's
counts), ran its arm's binary, and resolved exactly its arm's parameters. An arm's `threads`
overrides the spec's (an A/A by thread count is allowed: the fork noise band).
"""

import argparse
import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import threading
import tomllib

from ..core import Abort, Kind, Spawn, SpecError, Task, GPU_DEVICES, basic_lane, basic_lane_refusal
from .. import library
from ..stops import BAND_STOP

STUDIES = Path(__file__).resolve().parents[4] / "scripts/studies"
if str(STUDIES) not in sys.path:
    sys.path.insert(0, str(STUDIES))
import ab as abtool  # noqa: E402
from batch import seed_list  # noqa: E402
from .staging import pinned_config
from .build import simulation_arch

RESERVED = {"build", "early", "continuation", "full", "DONE"}
PRINT_LOCK = threading.Lock()


@contextlib.contextmanager
def logged(path):
    """ab.py reports with print(); capture it into the job's log (daemon logs use __stdout__)."""
    buffer = io.StringIO()
    with PRINT_LOCK, contextlib.redirect_stdout(buffer):
        try:
            yield buffer
        finally:
            with open(path, "a") as log:
                log.write(buffer.getvalue())


def listed(value):
    if value is None:
        return []
    return abtool.names([value] if isinstance(value, str) else [str(v) for v in value])


class AB(Kind):
    name = "ab"
    description = "guarded main-versus-branch effect check (ab.py guards, staged, tripwire)"

    def validate(self, spec, ctx):
        arms = ctx.require(spec, "arms", dict)
        if len(arms) < 2:
            raise SpecError("ab needs at least two arms; the first is the baseline")
        for name, arm in arms.items():
            if not abtool.re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", name) or name in RESERVED:
                raise SpecError(f"arm name {name!r} is unsafe or reserved")
            if not isinstance(arm, dict) or "tree" not in arm:
                raise SpecError(f"arm {name} needs a tree")
            if isinstance(arm.get("gpu"), str) and basic_lane(arm["gpu"]):
                raise SpecError(basic_lane_refusal(arm["gpu"], f"A/B arm {name}"))
            if arm.get("gpu", False) not in (False, "5090"):
                raise SpecError(f'arm {name}: gpu must be "5090" or false')
            if arm.get("pinned"):
                continue
            tree = ctx.path(spec, arm["tree"])
            if arm.get("bin"):
                if not arm.get("commit") or arm["commit"] == "working":
                    raise SpecError(f"arm {name}: a supplied bin needs commit = the binary's source commit")
                arm["bin"] = str(ctx.path(spec, arm["bin"]).resolve(strict=True))
            commit = arm.get("commit")
            pinned = ctx.resolve_commit(tree, None if commit in (None, "working") else commit)
            arm.update(tree=pinned["tree"], commit=pinned["commit"], dirty=pinned["dirty"], pinned=True)
            if arm.get("config"):
                arm["config"] = str(ctx.path(spec, arm["config"]))
            if "threads" in arm and (not isinstance(arm["threads"], int) or arm["threads"] < 1):
                raise SpecError(f"arm {name}: threads must be a positive integer")
        if spec.get("start_library") is not None:
            spec.setdefault("early_minute", 5)
            spec.setdefault("seeds", "library")  # every seed the library lists
        defaults = dict(config_path="config/desktop/terrarium-wide.toml", seeds="1-8", hours=2, threads=1,
                        early_minute=20, early_read=True, segment_min=15, preflight_only=False, slot_base=0,
                        stall_min=30, mem_gb=3)
        for key, value in defaults.items():
            spec.setdefault(key, value)
        spec["expect"] = listed(spec.get("expect"))
        spec["expect_metric"] = listed(spec.get("expect_metric"))
        lib = spec.get("start_library")
        if lib is not None:
            self.validate_library(spec, lib, ctx)
        else:
            spec["seed_list"] = seed_list(str(spec["seeds"]))
        if spec["threads"] < 1 or spec["segment_min"] < 1 or spec["early_minute"] < 1 or spec["hours"] <= 0:
            raise SpecError("require positive threads, minutes and hours")
        if not spec["preflight_only"] and spec["early_read"] and spec["expect_metric"] \
                and spec["hours"] * 60 < spec["early_minute"]:
            raise SpecError("hours ends before early_minute")
        return spec

    @staticmethod
    def validate_library(spec, lib, ctx):
        if not isinstance(lib, dict) or not isinstance(lib.get("ages"), list) or not lib["ages"]:
            raise SpecError("start_library needs ages = [minutes, ...]")
        try:
            ages = [int(a) for a in lib["ages"]]
            tolerance = int(lib.get("tolerance_min", 10))
            if lib.get("generation"):
                where = Path(lib["generation"])  # pinned at submit; a revalidation keeps it
            elif lib.get("path"):
                where = ctx.path(spec, lib["path"])
            else:
                where = library.default_root(ctx.repo) / library.default_name(spec["config_path"])
            generation, manifest = library.read(where)
            seeds = sorted({s["seed"] for s in manifest["saves"]}) if spec["seeds"] == "library" \
                else seed_list(str(spec["seeds"]))
            saves = library.select(manifest, generation, seeds, ages, tolerance)
        except (OSError, ValueError) as error:
            raise SpecError(f"start_library: {error}") from error
        if Path(manifest["config_path"]).name != Path(spec["config_path"]).name:
            raise SpecError(f"start_library: the library grew under {manifest['config_path']}, "
                            f"this job's config_path is {spec['config_path']}")
        if spec["early_minute"] < 3:
            raise SpecError("start_library: early_minute must reach the fork's first liveness check (3)")
        if spec["hours"] * 60 <= spec["early_minute"]:
            raise SpecError("start_library: hours must run past early_minute")
        lib.update(ages=ages, tolerance_min=tolerance, generation=str(generation), commit=manifest["commit"],
                   saves=saves)
        spec["seed_list"] = list(saves)

    @staticmethod
    def threads_of(spec, name):
        return spec["arms"][name].get("threads", spec["threads"])

    def keys(self, job, ctx, arch=None):
        arch = arch or job.state.get("arch", ctx.arch)
        return {name: ctx.binary(arm["tree"], arm["commit"], "voxel_census", arch=arch,
                                 dirty=arm.get("dirty", False))
                for name, arm in job.spec["arms"].items() if not arm.get("bin") or arch != ctx.arch}

    def inputs(self, job, ctx):
        # Config expansion/diff executes locally, even when the simulations are ARM.
        return list(dict.fromkeys([*self.keys(job, ctx, ctx.arch).values(), *self.keys(job, ctx).values()]))

    def stage_tasks(self, job, ctx, stage, hours, binaries, starts=None, seeds=None):
        spec, tasks = job.spec, []
        saves = (spec.get("start_library") or {}).get("saves")
        for seed in spec["seed_list"] if seeds is None else seeds:
            for name in spec["arms"]:
                root = job.out / stage / name / f"s{seed}"
                arm = spec["arms"][name]
                threads = self.threads_of(spec, name)
                gpu = arm.get("gpu") == "5090"
                relative = Path(arm["config"]).relative_to(arm["tree"]) if arm.get("config") else Path(spec["config_path"])
                config = job.out / name / "source" / relative
                files = {str(job.out / name): "{job}/" + name}
                fork = saves is not None and not starts
                if starts:
                    checkpoint = starts[name][str(seed)]
                    files[checkpoint] = "{job}/" + Path(checkpoint).relative_to(job.out).as_posix()
                    source = [f"load={checkpoint}"]
                elif fork:
                    # The library save, and the arm's set= lines from preflight (an @args file the
                    # census_resume launcher expands; a resume reads them back from run/args).
                    checkpoint = saves[str(seed)]["dir"]
                    files[checkpoint] = "{job}/library/" + name + "/" + str(seed)
                    source = [f"load={checkpoint}", f"@args={self.fork_args(job, name, seed)}",
                              f"params={root / 'params.toml'}"]
                else:
                    source = [f"config={config}", f"seed={seed}"]
                if binaries[name] == arm.get("bin"):
                    files[arm["bin"]] = "{job}/inputs/" + name + "/binary"
                argv = abtool.census_argv(binaries[name], hours, source, root, threads, spec["segment_min"])
                start_minute = float((Path(checkpoint) / "minute").read_text()) if starts or fork else 0
                resume = ["{python}", "{lab}/census_resume.py", binaries[name], "{out}", str(threads), *argv[1:]]
                if fork:
                    argv = list(resume)
                tasks.append(Task(name=f"{stage}-{name}-s{seed}", argv=argv, threads=threads,
                                  mem_gb=spec["mem_gb"], l3=True, arch=job.state.get("arch", ctx.arch),
                                  hosts=spec.get("hosts"), needs=list(spec.get("needs", [])), files=files,
                                  gpu="5090" if gpu else False, gpu_share=gpu,
                                  gpu_fallback=False,  # both arms on one card: never moved to the 5080
                                  vram_gb=1 if gpu else None,
                                  env={"MESA_VK_DEVICE_SELECT": GPU_DEVICES["5090"], "CUBARIUM_GPU": "5090",
                                       "CUBARIUM_WATER_GPU": "on"} if gpu else {},
                                  outputs=str(root),
                                  stdout=str(root / "census.csv"), stderr=str(root / "err.log"),
                                  inputs=[binaries[name][7:-1]] if binaries[name].startswith("{input:") else [],
                                  liveness=dict(minute_file="run/status", stall_min=spec["stall_min"]),
                                  fail_marker="run/FAILED", retries=1, resume_argv=resume, est_h=spec.get("est_h"),
                                  # Continuations load the early checkpoint from home (progress below).
                                  fetch_checkpoints=[f"run/ckpt/m{int(start_minute + spec['early_minute']):06d}"]
                                  if stage == "early" else False,
                                  meta=dict(stage=stage, arm=name, seed=seed, start_minute=start_minute,
                                            total_minutes=hours * 60)))
        return tasks

    @staticmethod
    def fork_args(job, name, unit):
        return job.out / name / "fork" / f"{unit}.json"

    def binaries(self, job, ctx, placeholders=True):
        keys = self.keys(job, ctx) if placeholders else self.keys(job, ctx, ctx.arch)
        result = {}
        for name, arm in job.spec["arms"].items():
            if name not in keys:
                result[name] = arm["bin"]
            elif placeholders:
                result[name] = "{input:" + keys[name] + "}"
            else:
                result[name] = job.inputs.get(keys[name]) or str(ctx.artifact(keys[name]))
        return result

    def horizons(self, spec):
        # A fork always runs the early stage: it ends in the identity tripwire.
        early = spec["early_read"] and bool(spec["expect_metric"]) or spec.get("start_library") is not None
        return early, (spec["early_minute"] / 60 if early else spec["hours"])

    def plan(self, job, ctx):
        job.state["arch"] = ctx.arch if job.spec["preflight_only"] else simulation_arch(job.spec, ctx)
        if job.spec["preflight_only"]:
            return []
        early, hours = self.horizons(job.spec)
        return self.stage_tasks(job, ctx, "early" if early else "full", hours, self.binaries(job, ctx))

    def preflight(self, job, ctx):
        spec = job.spec
        binaries = self.binaries(job, ctx, placeholders=False)
        arms = spec["arms"]
        args = argparse.Namespace(
            arm=[f"{n}={a['tree']}" for n, a in arms.items()], bin=[f"{n}={binaries[n]}" for n in arms],
            commit=[f"{n}={a['commit']}" for n, a in arms.items()],
            config=[f"{n}={a['config']}" for n, a in arms.items() if a.get("config")],
            config_path=spec["config_path"], preflight_only=True, pinned=True,
            dirty={n: a.get("dirty", False) for n, a in arms.items()})
        with logged(job.out / "preflight.log") as log:
            try:
                resolved = abtool.arm_inputs(args, job.out)
                for name, arm in resolved.items():
                    relative = Path(arm["config_path"]).relative_to(arm["tree"])
                    config = pinned_config(arm["tree"], arm["commit"], relative, job.out / name / "source")
                    arm.update(config=str(config), config_sha256=abtool.sha256(config))
                manifest = dict(arms=resolved, seeds=spec["seed_list"], expect=spec["expect"],
                                expect_metric=spec["expect_metric"], args={k: v for k, v in spec.items()
                                                                            if not k.startswith("_")}, lab_job=job.id)
                abtool.save_manifest(job.out, manifest)
                # An A/A by thread count (the fork noise band) has identical binaries and configs.
                by_threads = len({self.threads_of(spec, n) for n in arms}) > 1
                manifest["diff"] = abtool.preflight(job.out, resolved, spec["expect"], ctx.run_study,
                                                    spec["slot_base"], allow_identical=by_threads)
                # GPU-WATER-DEFAULT: off the 5090 lane labd forces the CPU water (the kill switch),
                # so arms that all resolve to GPU water and none takes the lane all step on the
                # CPU alike. Only a comparison that would run the backends differently is refused:
                # the arms resolve differently, or one GPU arm takes the lane and another does not.
                backends = {name: abtool.resolved_values(tomllib.loads((job.out / name / "expanded.toml").read_text()),
                                                         arm).get("world.water_backend") for name, arm in resolved.items()}
                on_lane = {name for name in resolved if arms[name].get("gpu") == "5090"}
                gpu_arms = [name for name, backend in backends.items() if backend == "gpu"]
                if len(set(backends.values())) > 1 or on_lane & set(gpu_arms):
                    for name in gpu_arms:
                        if name not in on_lane:
                            raise abtool.GuardError(f'arm {name}: GPU water requires gpu = "5090"')
                if spec.get("start_library") is not None:
                    manifest["fork"] = self.fork_preflight(job, ctx, resolved)
                abtool.save_manifest(job.out, manifest)
            except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
                return Abort(str(error))
        job.state["arms"] = resolved
        job.state["diff_keys"] = {n: len(d) for n, d in manifest["diff"].items()}
        job.state["preflight_log"] = log.getvalue()[-2000:]
        return None

    def fork_preflight(self, job, ctx, arms):
        """Each arm's set= lines over each library save, proved by probe (the code-default trap)."""
        spec, lib = job.spec, job.spec["start_library"]
        generation = Path(lib["generation"])
        baseline = next(iter(arms))
        fresh = {n: abtool.resolved_values(tomllib.loads((job.out / n / "expanded.toml").read_text()), arm)
                 for n, arm in arms.items()}
        grown = dict(tree=arms[baseline]["tree"], commit=lib["commit"])
        library_fresh = abtool.resolved_values(tomllib.loads((generation / "expanded.toml").read_text()), grown)
        world_args = library.world_check(fresh, library_fresh)
        prefix = abtool.prefix(ctx.run_study, spec["slot_base"])
        plan = {}
        for name, arm in arms.items():
            arm_world_args = world_args[name]
            world_keys = [k for k, arg in library.WORLD_LOAD_ARGS.items()
                          if any(a.startswith(arg + "=") for a in arm_world_args)]
            if arm_world_args:
                print(f"fork {name}: loads with {' '.join(arm_world_args)}", flush=True)
            folder = job.out / name / "fork"
            folder.mkdir(parents=True, exist_ok=True)
            for unit, save in lib["saves"].items():
                loaded = folder / f"{unit}.loaded.toml"
                command = prefix + [arm["binary"], "0", f"load={save['dir']}", f"params={loaded}", "threads=1"]
                try:
                    data = abtool.parameter_probe(command, loaded, folder / f"{unit}.loaded.log")
                except abtool.GuardError as error:
                    raise abtool.GuardError(f"library needs a regrow: arm {name}'s binary ({arm['commit'][:8]}) "
                                            f"refuses save {save['dir']}: {error}") from error
                sets = library.sets_for(fresh[name], abtool.resolved_values(data, arm))
                extra = sets + arm_world_args
                self.fork_args(job, name, unit).write_text(json.dumps(extra, indent=0) + "\n")
                proved = folder / f"{unit}.params.toml"
                command = prefix + [arm["binary"], "0", f"load={save['dir']}", *extra, f"params={proved}", "threads=1"]
                try:
                    data = abtool.parameter_probe(command, proved, folder / f"{unit}.params.log")
                except abtool.GuardError as error:
                    raise abtool.GuardError(f"arm {name} save {unit}: the set= lines do not load: {error}") from error
                wrong = library.mismatches(fresh[name], abtool.resolved_values(data, arm), keys=world_keys)
                if wrong:
                    raise abtool.GuardError(f"arm {name} save {unit}: set= cannot bring {len(wrong)} keys to the "
                                            f"arm's own resolution ({', '.join(wrong[:8])}); found fresh")
                plan.setdefault(name, {})[unit] = dict(sets=len(sets), world=arm_world_args, save=save["dir"],
                                                       params=str(proved))
            print(f"fork {name}: {plan[name][next(iter(plan[name]))]['sets']} set= lines over the library's "
                  f"config ({generation.name})", flush=True)
        job.state["fork"] = plan
        return plan

    def identity(self, job, views):
        """The minute 2-5 tripwire: every early fork run loaded its save and ran its own arm."""
        saves = job.spec["start_library"]["saves"]
        problems = []
        for view in views:
            if view.state != "done":
                continue
            name, unit = view.task.meta["arm"], str(view.task.meta["seed"])
            arm = job.state["arms"][name]
            expected = abtool.resolved_values(
                tomllib.loads(Path(job.state["fork"][name][unit]["params"]).read_text()), arm)
            for problem in library.identity(view.out, name, arm, saves[unit], expected,
                                            lambda data, arm=arm: abtool.resolved_values(data, arm), unit):
                problems.append(f"{view.name}: {problem}")
        return problems

    @staticmethod
    def band_stopped(view):
        """A run a band stop rule ended early (its pair was decided): finished, not missing."""
        return view.state in ("cancelled", "skipped") and (getattr(view, "reason", None) or "").startswith(BAND_STOP)

    @classmethod
    def complete_seeds(cls, job, views):
        """Seeds whose every arm finished this stage; a lost or failed run leaves its seed unpaired."""
        arms = list(job.spec["arms"])
        done = {(v.task.meta.get("arm"), str(v.task.meta.get("seed"))) for v in views
                if v.state == "done" or cls.band_stopped(v)}
        seeds = {str(v.task.meta.get("seed")) for v in views}
        return [s for s in job.spec["seed_list"] if str(s) in seeds and all((a, str(s)) in done for a in arms)]

    @classmethod
    def missing(cls, views):
        return [v for v in views if v.state != "done" and not cls.band_stopped(v)]

    def progress(self, job, task, ctx):
        # A lost or failed run no longer aborts the job: the stage waits for its other runs, then
        # carries on with the seeds whose every arm finished (Wrysk 2026-10-11: one host reboot
        # killed eight healthy runs). Only a stage with no complete seed aborts.
        if task is None:
            return None
        stage = task.task.meta.get("stage")
        views = [v for v in job.tasks.values() if v.task.meta.get("stage") == stage]
        if any(v.state in ("pending", "running") for v in views):
            return None
        missing = self.missing(views)
        seeds = self.complete_seeds(job, views)
        lost = ", ".join(f"{v.name} {v.state} ({v.reason})" for v in missing)
        if not seeds:
            return Abort(f"{stage}: no seed has every arm done, nothing to compare; missing: {lost}")
        if stage != "early":
            return None
        if missing:
            dropped = [s for s in job.spec["seed_list"] if s not in seeds]  # seeds are seed_list members
            job.state["dropped_seeds"] = {str(s): [f"{v.name} {v.state} ({v.reason})" for v in missing
                                                   if str(v.task.meta.get("seed")) == str(s)] for s in dropped}
            with open(job.out / "early.log", "a") as log:
                for seed, why in job.state["dropped_seeds"].items():
                    log.write(f"dropped seed {seed} from every arm's continuation: {'; '.join(why)}\n")
        # A pair a band stop rule already decided has no continuation.
        decided = job.state.get("_lab_stop", {}).get("band", {})
        seeds = [s for s in seeds if str(s) not in decided]
        if not seeds:
            return None
        spec = job.spec
        arms = job.state["arms"]
        lib = spec.get("start_library")
        if lib is not None:
            problems = self.identity(job, views)
            with open(job.out / "early.log", "a") as log:
                log.write("identity tripwire: " + ("; ".join(problems) if problems else
                          f"every run loaded its library save and ran its own arm ({len(views)} runs)") + "\n")
            if problems:
                return Abort("identity tripwire: " + "; ".join(problems[:6]))
        minute = {u: lib["saves"][u]["minute"] + spec["early_minute"] for u in lib["saves"]} if lib else spec["early_minute"]
        if spec["early_read"] and spec["expect_metric"]:
            with logged(job.out / "early.log"):
                try:
                    different = abtool.early_read(job.out, job.out / "early", list(arms), seeds,
                                                  spec["expect_metric"], minute)
                except (OSError, ValueError) as error:
                    return Abort(f"early read: {error}")
            if not different:
                return Abort("early-identical: every expected metric identical across all seeds")
        rest = spec["hours"] - spec["early_minute"] / 60
        if rest <= 0:
            return None
        starts = {}
        for view in views:
            if str(view.task.meta.get("seed")) not in {str(s) for s in seeds}:
                continue
            at = minute[str(view.task.meta["seed"])] if isinstance(minute, dict) else minute
            checkpoint = view.out / "run/ckpt" / f"m{at:06d}"
            if not (checkpoint / "minute").is_file():
                return Abort(f"missing early checkpoint: {checkpoint}")
            starts.setdefault(view.task.meta["arm"], {})[str(view.task.meta["seed"])] = str(checkpoint)
        try:
            for arm in arms.values():
                abtool.unchanged(arm)
        except ValueError as error:
            return Abort(str(error))
        binaries = self.binaries(job, ctx)
        return Spawn(self.stage_tasks(job, ctx, "continuation", rest, binaries, starts, seeds))

    def census_runs(self, job, ctx):
        from ..stops import CensusRun
        return [CensusRun(name, str(seed), [job.out / stage / name / f"s{seed}" / "census.csv"
                                          for stage in ("full", "early", "continuation")])
                for seed in job.spec["seed_list"] for name in job.spec["arms"]]

    def finish(self, job, ctx):
        if job.spec["preflight_only"]:
            head = "preflight-only: passed; no study launched" if job.state.get("arms") else "preflight did not pass"
        else:
            stages = {}
            for view in job.tasks.values():
                stage = view.task.meta.get("stage")
                stages.setdefault(stage, {}).setdefault(view.state, 0)
                stages[stage][view.state] += 1
            head = "stages: " + "; ".join(f"{s} " + ", ".join(f"{n} {k}" for k, n in c.items()) for s, c in stages.items())
            missing = self.missing(job.tasks.values())
            if missing:
                # Missing runs lead the first line: it becomes the job's reason in lab status/wait.
                head = (f"{len(missing)} missing run{'s' if len(missing) != 1 else ''}: "
                        + ", ".join(f"{v.task.name} {v.state}" for v in missing) + "; " + head)
                for view in missing:
                    meta = view.task.meta
                    head += (f"\nmissing: arm={meta.get('arm', '?')} seed={meta.get('seed', '?')} "
                             f"stage={meta.get('stage', '?')} state={view.state} "
                             f"reason={getattr(view, 'reason', None) or '-'}")
                for seed, why in job.state.get("dropped_seeds", {}).items():
                    head += f"\ndropped seed {seed} from continuations: {'; '.join(why)}"
            for unit, verdict in job.state.get("_lab_stop", {}).get("band", {}).items():
                head += f"\n{verdict['reason']}"
        diffs = ", ".join(f"{n}: {k} changed keys" for n, k in job.state.get("diff_keys", {}).items())
        return f"{head}\npreflight diff: {diffs or '-'}\n{job.state.get('preflight_log', '')}"
