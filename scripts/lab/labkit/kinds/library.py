"""library: grow the saved-start library from a soak of main (FORK-LIB; labkit/library.py).

    kind = "library"
    config_path = "config/desktop/terrarium-wide.toml"
    tree = "/home/wrysk/wryskware/cubarium"
    commit = "HEAD"                 # pinned at submit
    bin = "runs/bins/voxel_census.b1db1499"   # optional: that commit's binary; else a cached build
    seeds = "1-4"
    ages = [200, 240, 600, 720]     # sim minutes kept; checkpoints every gcd(ages) minutes
    threads = 3
    hours = 12                      # optional; default max(ages) / 60
    library = "runs/checkpoints/library/terrarium-wide"   # optional; default by config stem
    est_h = 14

One staged census per seed founds the config at the pinned commit and checkpoints every
gcd(ages) minutes (its first liveness check ends at the first of them). When every run has
ended, the saves nearest each age whose run passed the staged liveness check through that
minute become a new library generation (manifest per save: commit, expanded-config hash, seed,
minute, verdict) and `current` points at it. `lab library` lists the libraries.
"""

import datetime
import math
from pathlib import Path

from ..core import Abort, Kind, SpecError, Task
from .. import library
from .ab import abtool, seed_list
from .build import simulation_arch
from .staging import pinned_config


class Library(Kind):
    name = "library"
    description = "soak of main that keeps grown saves for ab forks (start_library)"

    def validate(self, spec, ctx):
        spec.setdefault("config_path", "config/desktop/terrarium-wide.toml")
        relative = Path(spec["config_path"])
        if relative.is_absolute() or ".." in relative.parts or relative.parts[:1] != ("config",):
            raise SpecError("config_path must be a relative path under config/")
        ages = spec.get("ages")
        if not isinstance(ages, list) or not ages or not all(isinstance(a, int) and a > 0 for a in ages):
            raise SpecError("library needs ages = [positive whole sim minutes, ...]")
        step = math.gcd(*ages)
        if step < 10:
            raise SpecError(f"ages {ages} share a step of {step} min; the soak checkpoints every gcd(ages) "
                            "minutes, so it must be at least 10")
        spec["segment_min"] = step
        spec.setdefault("hours", max(ages) / 60)
        if spec["hours"] * 60 < max(ages):
            raise SpecError("hours ends before the oldest age")
        spec.setdefault("threads", 3)
        spec.setdefault("mem_gb", 3)
        spec.setdefault("stall_min", 30)
        spec.setdefault("seeds", "1-4")
        spec["seed_list"] = seed_list(str(spec["seeds"]))
        if not spec.get("pinned"):
            pinned = ctx.resolve_commit(ctx.path(spec, spec.get("tree", ".")),
                                        None if spec.get("commit") in (None, "working") else spec["commit"])
            spec.update(tree=pinned["tree"], commit=pinned["commit"], dirty=pinned["dirty"], pinned=True)
        if spec.get("dirty"):
            raise SpecError("a library grows from a commit; commit the tree first")
        if spec.get("bin"):
            spec["bin"] = str(ctx.path(spec, spec["bin"]).resolve(strict=True))
        spec["library"] = str(ctx.path(spec, spec["library"]) if spec.get("library")
                              else library.default_root(ctx.repo) / library.default_name(spec["config_path"]))
        return spec

    def key(self, job, ctx, arch=None):
        return ctx.binary(job.spec["tree"], job.spec["commit"], "voxel_census", arch=arch or job.state.get("arch", ctx.arch))

    def inputs(self, job, ctx):
        if job.spec.get("bin"):
            return []
        return list(dict.fromkeys([self.key(job, ctx, ctx.arch), self.key(job, ctx)]))

    def binary(self, job, ctx, local=False):
        if job.spec.get("bin"):
            return job.spec["bin"]
        if local:
            key = self.key(job, ctx, ctx.arch)
            return job.inputs.get(key) or str(ctx.artifact(key))
        return "{input:" + self.key(job, ctx) + "}"

    def config(self, job):
        return job.out / "source" / job.spec["config_path"]

    def plan(self, job, ctx):
        spec = job.spec
        job.state["arch"] = simulation_arch(spec, ctx)
        binary = self.binary(job, ctx)
        files = {str(job.out / "source"): "{job}/source"}
        if spec.get("bin"):
            if job.state["arch"] != ctx.arch:
                raise SpecError("a library on another arch needs a cached build, not bin")
            files[spec["bin"]] = "{job}/inputs/binary"
        keep = int(spec["hours"] * 60 // spec["segment_min"]) + 3
        tasks = []
        for seed in spec["seed_list"]:
            root = job.out / "grow" / f"s{seed}"
            argv = abtool.census_argv(binary, spec["hours"], [f"config={self.config(job)}", f"seed={seed}"], root,
                                      spec["threads"], spec["segment_min"], check_minute=spec["segment_min"])
            argv = [f"keep={keep}" if a.startswith("keep=") else a for a in argv]
            resume = ["{python}", "{lab}/census_resume.py", binary, "{out}", str(spec["threads"]), *argv[1:]]
            tasks.append(Task(name=f"grow-s{seed}", argv=argv, threads=spec["threads"], mem_gb=spec["mem_gb"], l3=True,
                              arch=job.state["arch"], hosts=spec.get("hosts"), needs=list(spec.get("needs", [])),
                              files=dict(files), outputs=str(root),
                              stdout=str(root / "census.csv"), stderr=str(root / "err.log"),
                              inputs=[] if spec.get("bin") else [self.key(job, ctx)],
                              liveness=dict(minute_file="run/status", stall_min=spec["stall_min"]),
                              fail_marker="run/FAILED", retries=1, resume_argv=resume, est_h=spec.get("est_h"),
                              meta=dict(stage="grow", seed=seed, start_minute=0, total_minutes=spec["hours"] * 60)))
        return tasks

    def preflight(self, job, ctx):
        spec = job.spec
        try:
            config = pinned_config(spec["tree"], spec["commit"], Path(spec["config_path"]), job.out / "source")
            binary = self.binary(job, ctx, local=True)
            target = job.out / "expanded.toml"
            command = abtool.prefix(ctx.run_study, 0) + [binary, "0", f"config={config}", f"params={target}", "threads=1"]
            abtool.parameter_probe(command, target, job.out / "params.log")
        except (OSError, ValueError, RuntimeError) as error:
            return Abort(f"library preflight: {error}")
        job.state.update(config_sha256=abtool.sha256(config), expanded_sha256=abtool.sha256(target))
        return None

    def progress(self, job, task, ctx):
        if task is None or job.state.get("published") \
                or any(v.state in ("pending", "running") for v in job.tasks.values()):
            return None
        spec = job.spec
        sources = [dict(seed=v.task.meta["seed"], runs=[v.out / "run"], census=v.out / "census.csv")
                   for v in sorted(job.tasks.values(), key=lambda v: str(v.task.meta["seed"]))
                   if (v.out / "run/status").is_file()]
        root, name = Path(spec["library"]).parent, Path(spec["library"]).name
        generation = f"{datetime.date.today():%Y%m%d}-{spec['commit'][:8]}"
        if (root / name / generation).exists():
            generation += f"-{job.id[-4:]}"
        try:
            target, manifest = library.publish(root, name, generation, sources, spec["ages"], spec["commit"],
                                               spec["config_path"], job.state.get("config_sha256"),
                                               job.out / "expanded.toml", f"lab job {job.id}")
        except (OSError, ValueError) as error:
            return Abort(f"library publish: {error}")
        job.state["published"] = dict(path=str(target), saves=len(manifest["saves"]), refused=manifest["refused"])
        if not manifest["saves"]:
            return Abort(f"library: no save passed liveness; refused: {manifest['refused']}")
        return None

    def census_runs(self, job, ctx):
        from ..stops import CensusRun
        return [CensusRun("grow", str(seed), [job.out / "grow" / f"s{seed}" / "census.csv"])
                for seed in job.spec["seed_list"]]

    def finish(self, job, ctx):
        published = job.state.get("published")
        if not published:
            return "library: nothing published"
        refused = "; ".join(f"s{r['seed']} age {r['age']}: {r['reason'][:100]}" for r in published["refused"])
        return (f"library: {published['saves']} saves published to {published['path']} (current)\n"
                f"refused: {refused or '-'}\n" + library.listing(Path(published["path"]).parent.parent))
