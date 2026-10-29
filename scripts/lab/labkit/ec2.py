"""EC2 offload: estimate, ask, launch only on an explicit approval, always tear down.

States (persisted in kv 'ec2'):
  idle             nothing up; no request open
  approval-needed  eligible tasks exist and EC2 is worth it; event approval-needed sent once
  launching        approved: `aws-graviton.sh up` returned an instance id; waiting for IP/ready
  up               host schedulable; limits enforced every tick
  down-failed      `down` failed (e.g. expired login): reported loudly, retried every tick
  blocked-auth     `up` failed on an expired AWS login: reported, never "fixed"; needs a new approve

One approval = one launch, with instance type, max hours and max dollars. The daemon calls
`down` when the queue drains (no eligible pending and nothing running there), when the hour
or dollar limit is reached, and on spot loss it requeues the lost tasks (they resume from
fetched checkpoints) and opens a new request: a replacement launch needs its own go.
Sustained low fill plans tail moves (tail_plan): the longest checkpointed tasks move to free,
reservation-safe local capacity under a claim, using the same commit's x86_64 binary, when the
earlier drain saves more billed time than the move costs; then the normal drain downs the host.
Spot losses per type steer the next request to the type's fallback (`steer`). Approval estimates
include a greedy fill profile, mean busy share and idle dollars, sized from learned etas once
EC2's learned speed is backed (`sizing`); these are information, not approval gates.
`up` also gets --hours ceil(max_hours), so the host's own shutdown timer is a second guard. labd
counts hours from its launch request (before `up` runs, so before the host boots) and starts its
own limit down `limit_margin_min` before max_hours (`hour_limit`), so the fetch home finishes while
the host is still up (2026-10-28: the host timer won the race and every fetch failed). A down labd
decides itself (limit, drain, launch timeout) requeues each task blameless; one whose fetch
succeeded and whose checkpoint validates at home takes its home (native) spec (`down`).

S3 (optional: `s3_bucket`, `s3_region`, `instance_profile` in [ec2]): `up` attaches the
instance profile when one is named; at host-up labd checks on the instance whether its aws cli
can list the bucket and records that per instance (`ec2-s3` event). Only a capable instance
copies checkpoints to `ckpt/` at each remote probe, pulls them on resume, and uses `bin/`.
"""

import json
import math
import os
from pathlib import Path
import re
import secrets
import subprocess
import time
from types import SimpleNamespace

from .hosts import Host, allowed, could_ever_fit, decode_group, fits, late_reservations, mem_available_gb
from .core import SpecError, Task
from .preempt import frozen_seconds
from .census_resume import latest_checkpoint
from . import budget as budget_mod
from . import providers
from .kinds.build import Build
from . import transfer

# [ec2] settings for tail moves, spot-loss steering and learned sizing, with these defaults; nothing
# else in labd repeats them (config/lab/hosts.toml overrides each). Tail moves follow the review's
# finding 3 (design/7_Research/astra-labd-advisor-2026-10-28.md): reservation-safe destinations, a
# capacity claim from decision to start, validated checkpoints and a positive conservative benefit.
DEFAULTS = dict(
    tail_fraction=0.5,             # cheap pre-filter: plan only at or below this share of usable threads charged
    tail_hold_min=10,              # ... once that low fill, with nothing EC2-eligible waiting, has lasted this long
    tail_check_s=120,              # ... and then at most this often
    tail_min_benefit_usd=0.05,     # a plan runs only when its conservative benefit exceeds this (a noise floor)
    tail_max_delay_frac=0.1,       # a move never makes a result later: typical time at home <= EC2's left x (1 + this)
    tail_local_usd_thread_h=None,  # a local thread-hour's worth; None: the instance's spot price per vCPU-hour
    tail_ckpt_gb=2.0,              # GB a run's checkpoint fetch is charged when home holds none to size it by
    tail_task_cooldown_h=6.0,      # a task moved this recently is not moved again
    tail_instance_cooldown_min=15.0,  # after a plan runs, the instance's next plan waits this long
    tail_claim_ttl_min=60.0,       # a claim whose task has not started on its host by then is dropped
    spot_loss_limit=2,             # this many spot losses of one type within the window ...
    spot_loss_window_h=24.0,       # ... make the next request prefer that type's configured fallback
    learned_speed_min_keys=5,      # a learned host speed counts once this many workload keys back it
    limit_margin_min=15.0,         # the limit down starts this long before max_hours (counted from the
                                   # launch request), so its fetch home beats the host's own shutdown
                                   # timer; the margin takes at most half of a tiny approval (hour_limit)
)
CLAIMS = "ec2-tail-claims"         # kv: {"job/task": claim} (Ec2Pool.claim)
MOVES = "ec2-tail-moves"           # kv: {"job/task": time of its last tail move} (the task cooldown)
LOSSES = "ec2-spot-losses"         # kv: [{t, type, instance}] (the spot-loss window)

AUTH = re.compile(r"ExpiredToken|expired|Unable to locate credentials|InvalidClientTokenId|AuthFailure|"
                  r"sso|SignatureDoesNotMatch|could not be found in the credential", re.I)


def estimate(pending, running, hosts, hours_of=None):
    """Makespan estimate (hours): max(longest task, thread-hours / capacity). Tasks without
    est_h are counted as unknown. Returns (hours or None, unknown count).

    `hours_of(task)` -> (wall hours of its work, wall hours of its longest case) on the one host
    in `hosts`, or None to use est_h / speed (Ec2Pool.sizing: learned eta and host speed)."""
    if hours_of is not None:
        host = hosts[0]
        work, longest, unknown = 0.0, 0.0, 0
        for task in pending:
            known = hours_of(task)
            if known is None:
                if task.est_h is None:
                    unknown += 1
                    continue
                known = (task.est_h / host.speed,) * 2
            work += task.threads * known[0]
            longest = max(longest, known[0], known[1])
        if host.usable <= 0:
            return (None if work else 0.0), unknown
        return max(longest, work / host.usable), unknown
    capacity = sum(h.usable * h.speed for h in hosts if h.up)
    unknown = sum(1 for t in pending if t.est_h is None) + sum(1 for t, _ in running if t.est_h is None)
    work, longest = 0.0, 0.0
    for task in pending:
        if task.est_h is not None:
            work += task.threads * task.est_h
            longest = max(longest, task.est_h)
    for task, elapsed in running:
        if task.est_h is not None:
            left = max(0.0, task.est_h - elapsed / 3600)
            work += task.threads * left
            longest = max(longest, left)
    if capacity <= 0:
        return (None if work else 0.0), unknown
    speed = max((h.speed for h in hosts), default=1.0)
    return max(longest / speed, work / capacity), unknown


def fill_profile(tasks, host, builds=(), setup_h=0, hours_of=None):
    """Longest-first list schedule, charging usable threads and memory, plus serial builds.

    A missing duration makes the profile unknown; no invented work enters the integral.
    `hours_of` (as in `estimate`) gives a task's wall hours on `host`; else est_h / speed.
    """
    def hours(task):
        known = hours_of(task) if hours_of is not None else None
        if known is not None:
            return known[0]
        return None if task.est_h is None else task.est_h / host.speed

    durations = {id(t): hours(t) for t in tasks}
    if any(v is None for v in durations.values()) or any(t.est_h is None for t in builds) or host.usable <= 0:
        return dict(fill_profile=None, fill_mean=None, idle_usd=None)
    segments = []

    def segment(threads, hours):
        if hours <= 0:
            return
        fraction = threads / host.usable
        if segments and math.isclose(segments[-1]["fraction"], fraction):
            segments[-1]["hours"] += hours
        else:
            segments.append(dict(fraction=fraction, hours=hours))

    segment(0, setup_h)
    for task in builds:
        segment(task.threads, task.est_h / host.speed)
    pending = sorted((t for t in tasks if durations[id(t)] > 0), key=lambda t: -durations[id(t)])
    active, now = [], 0.0
    while pending or active:
        threads = sum(t.threads for _, t in active)
        memory = sum(t.mem_gb for _, t in active)
        for task in pending[:]:
            if threads + task.threads <= host.usable and memory + task.mem_gb <= host.max_mem_gb:
                active.append((now + durations[id(task)], task))
                pending.remove(task)
                threads += task.threads
                memory += task.mem_gb
        if not active:
            return dict(fill_profile=None, fill_mean=None, idle_usd=None)
        end = min(end for end, _ in active)
        segment(threads, end - now)
        active = [(finish, task) for finish, task in active if finish > end]
        now = end
    paid = sum(s["hours"] for s in segments)
    busy = sum(s["fraction"] * s["hours"] for s in segments)
    return dict(fill_profile=segments, fill_mean=busy / paid if paid else 0,
                idle_usd=(paid - busy) * host.price_usd_h, schedule_h=paid)


def fill_label(details):
    segments = details.get("fill_profile")
    if segments is None:
        return "fill unknown; idle $?; mean ?"
    if len(segments) > 5:
        middle = segments[2:-2]
        hours = sum(s["hours"] for s in middle)
        segments = [*segments[:2], dict(fraction=sum(s["fraction"] * s["hours"] for s in middle) / hours,
                                       hours=hours), *segments[-2:]]
    profile = " | ".join(f"{s['fraction']:.0%} {s['hours']:.2g} h" for s in segments)
    return f"fill {profile}; idle ${details['idle_usd']:.2f}; mean {details['fill_mean']:.0%}"


def task_pieces(task):
    """[(world dir, start minute, minutes of work)] of a simulation task: one, or a batch's children."""
    root = Path(task.outputs)
    if task.meta.get("batch"):
        manifest = json.loads((root / "batch/batch.json").read_text())
        return [(root / "batch" / r["arm"] / f"s{r['seed']}",
                 float(manifest.get("load_minutes", {}).get(str(r["seed"]), 0)),
                 float(manifest["args"]["hours"]) * 60) for r in manifest["runs"]]
    return [(root, task.meta["start_minute"], task.meta["total_minutes"])]


def unfinished_runs(task):
    """The run dirs of a task's started, unfinished worlds (each needs a checkpoint to move)."""
    runs = []
    for child, _, _ in task_pieces(task):
        run = child / "run"
        if (run / "DONE").exists() or (not (run / "status").exists() and task.meta.get("batch")):
            continue
        runs.append(run)
    return runs


def fetch_gb(task, default_gb):
    """GB a move's blocking fetch may bring, on the high side: per unfinished run, the largest
    complete checkpoint home holds for it (uncompressed; the fetch compresses), else default_gb."""
    total = 0.0
    for run in unfinished_runs(task):
        sizes = []
        try:
            children = list((run / "ckpt").iterdir())
        except OSError:
            children = []
        for child in children:
            if transfer.checkpoint_minute(child) is not None:
                sizes.append(transfer.tree_size(child) / budget_mod.GB)
        total += max(sizes) if sizes else float(default_gb)
    return total


def egress_usd(month_gb, gb, egress):
    """What `gb` more GB out this month costs: only the part past the free allowance is billed."""
    free, price = egress["free_gb"], egress["usd_gb"]
    return (max(0.0, month_gb + gb - free) - max(0.0, month_gb - free)) * price


def tail_progress(task, seen=None):
    """Work fractions left and replayed, using absolute minutes relative to the stage start.

    `seen` {run_rel: checkpoint name}: the instance's newest checkpoints as the last mirror
    listed them (EC2 mirrors leave checkpoints there); home's own count too. Every started,
    unfinished run needs a complete checkpoint (transfer.checkpoint_minute, home's or the host's
    own listing by the same predicate), else None: a move would restart it."""
    root = Path(task.outputs)
    seen = seen or {}
    pieces = task_pieces(task)
    done, saved, total, minutes = 0.0, 0.0, 0.0, []
    for child, start, work in pieces:
        if not all(math.isfinite(v) for v in (start, work)) or work <= 0:
            return None
        total += work
        run = child / "run"
        if (run / "DONE").exists():
            done += work
            saved += work
            continue
        if not (run / "status").exists() and task.meta.get("batch"):
            continue  # not-yet-started batch child
        fields = dict(token.split("=", 1) for token in (run / "status").read_text().split() if "=" in token)
        current = float(fields["minute"])
        checkpoint, _ = latest_checkpoint(run)
        remote = transfer.name_minute(seen.get(run.relative_to(root).as_posix()))
        if remote is not None and (checkpoint is None or remote > checkpoint):
            checkpoint = remote
        if checkpoint is None or not (run / "args").is_file():
            return None
        if not all(math.isfinite(v) for v in (start, work, current, checkpoint)) or work <= 0:
            return None
        done += min(work, max(0, current - start))
        saved += min(work, max(0, checkpoint - start))
        minutes.append(checkpoint)
    if total <= 0 or not minutes:
        return None
    return (total - done) / total, max(0, done - saved) / total, min(minutes)


class Ec2Pool:
    def __init__(self, daemon):
        self.d = daemon
        self.cfg = daemon.inv.ec2
        self.s = daemon.store.kv_get("ec2", dict(state="idle"))
        self.host = None
        self.claims = daemon.store.kv_get(CLAIMS, {})
        if self.s.get("state") == "up" and self.s.get("ip"):
            self.host = self.make_host(self.s["ip"])

    # ---------------------------------------------------------------- helpers
    def save(self):
        self.d.store.kv_set("ec2", self.s)

    def opt(self, key):
        """An [ec2] setting, else its DEFAULTS value."""
        value = self.cfg.get(key, DEFAULTS[key]) if self.cfg else DEFAULTS[key]
        return None if value is None else float(value)

    def hour_limit(self):
        """Hours after the launch request at which labd's limit down starts: the approval's
        max_hours less `limit_margin_min`. The host's own timer halts it at boot + ceil(max_hours),
        and boot comes after the request, so labd's down (and its fetch home) runs with at least
        the margin to spare. The margin takes at most half the approval: a tiny one (max_hours
        under twice the margin) still runs half its hours, never downs at once."""
        hours = float(self.s.get("max_hours", math.inf))
        if not math.isfinite(hours):
            return hours
        margin = max(0.0, (self.opt("limit_margin_min") or 0.0) / 60)
        return hours - min(margin, hours / 2)

    def budget(self):
        """Granted, spent, committed and remaining EC2 dollars (budget.summary)."""
        return budget_mod.summary(self.d.store, self.s, lambda t: self.type_info(t)[1].get("spot_usd_h"),
                                  self.d.clock(), self.d.paths.events, egress=self.cfg)

    def transfer_usd(self):
        """The running instance's transfer dollars (its marginal share of the month's egress bill)."""
        running = self.budget()["running"]
        return running["transfer_usd"] if running else 0.0

    def ended(self, reason, hours, usd):
        """Record a terminated instance's spend (the budget's source of truth)."""
        budget_mod.record_spend(self.d.store, self.s.get("instance"), self.s.get("approval"), self.d.clock(),
                                hours, usd, reason)

    def type_info(self, name=None):
        name = name or (self.cfg.get("types") or ["c7g.16xlarge"])[0]
        info = self.d.inv.instance_type(name)
        return name, info

    def mem_limit(self, info):
        """A dedicated instance may use its memory less `reserve_mem_gb`; `max_mem_gb`, when set,
        is an extra ceiling (the desktop's 64 GB limit halved what a 128 GB host could run)."""
        mem = info.get("mem_gb", 128)
        limit = mem - float(self.cfg.get("reserve_mem_gb", 0))
        if "max_mem_gb" in self.cfg:
            limit = min(limit, self.cfg["max_mem_gb"])
        return max(0, limit)

    def type_host(self, name):
        """A planning Host for instance type `name` (not up, never scheduled)."""
        info = self.d.inv.instance_type(name)
        return Host(name="ec2", kind="ec2", arch=info.get("arch", "aarch64"), cpus=info.get("cpus", 64),
                    groups=None, mem_gb=info.get("mem_gb", 128),
                    max_mem_gb=self.mem_limit(info),
                    max_cpu_fraction=self.cfg.get("max_cpu_fraction", 0.9),
                    reserve_cpus=self.cfg.get("reserve_cpus", 1), speed=info.get("speed", 1.0),
                    price_usd_h=info.get("spot_usd_h", 0.0))

    def potential_hosts(self):
        if not self.cfg:
            return []
        return [self.type_host(name) for name in self.cfg.get("types", [])]

    def approved_types(self):
        """The types a request may name: the configured candidates and their configured, priced
        fallbacks. Nothing else is ever chosen."""
        names = list(self.cfg.get("types", []))
        for name in list(names):
            fallback = self.d.inv.instance_type(name).get("fallback")
            if fallback and fallback not in names and self.d.inv.instance_type(fallback).get("spot_usd_h") is not None:
                names.append(fallback)
        return names

    def s3(self, host_name):
        """(bucket, region) when host_name is this instance and it can list the bucket; else None:
        without a bucket configured or without access, every S3 path is off."""
        bucket = self.cfg.get("s3_bucket")
        if host_name != "ec2" or not bucket or not self.s.get("s3"):
            return None
        return bucket, self.cfg.get("s3_region", "us-east-1")

    def probe_s3(self):
        """At host-up: can this instance's aws cli (its instance role) list the bucket?"""
        bucket = self.cfg.get("s3_bucket")
        if not bucket:
            self.s.pop("s3", None)
            return
        region = self.cfg.get("s3_region", "us-east-1")
        try:
            done = self.d.transports["ec2"].run(transfer.s3_probe_script(bucket, region), timeout=60)
            capable, detail = done.returncode == 0 and "S3-OK" in done.stdout, (done.stdout + done.stderr).strip()
        except (OSError, subprocess.SubprocessError) as error:
            capable, detail = False, str(error)
        self.s["s3"] = capable
        self.save()
        self.d.events.emit("ec2-s3", instance=self.s.get("instance"), bucket=bucket, capable=capable,
                           detail=None if capable else detail[-300:])

    def make_host(self, ip):
        name, info = self.type_info(self.s.get("type"))
        host = Host(name="ec2", kind="ec2", arch=info.get("arch", "aarch64"), cpus=info.get("cpus", 64),
                    groups=None, mem_gb=info.get("mem_gb", 128),
                    max_mem_gb=self.mem_limit(info),
                    max_cpu_fraction=self.cfg.get("max_cpu_fraction", 0.9),
                    reserve_cpus=self.cfg.get("reserve_cpus", 1), idle=False,
                    launcher=self.cfg.get("launcher", "setsid"), root=self.cfg.get("root"),
                    python=self.cfg.get("python", "python3.11"), speed=info.get("speed", 1.0),
                    price_usd_h=info.get("spot_usd_h", 0.0),
                    address=None if self.cfg.get("transport") == "local" else f"{self.cfg.get('user', 'ec2-user')}@{ip}",
                    ssh_options=["-i", os.path.expanduser(self.cfg.get("ssh_key", "~/.ssh/cubarium-aws.pem")),
                                 "-o", "StrictHostKeyChecking=accept-new"])
        self.d._connect(host)
        return host

    def script(self, *args, timeout=300):
        path = self.d.ctx.path({}, self.cfg.get("script", "scripts/aws-graviton.sh"))
        done = subprocess.run([str(path), *args], capture_output=True, text=True, timeout=timeout,
                              cwd=self.d.paths.repo, stdin=subprocess.DEVNULL)
        return done

    def probe_host(self):
        """EC2 is outside the static inventory, so probe its execution-host L3 groups here."""
        try:
            info = self.d.probe(self.host)
        except (OSError, subprocess.SubprocessError) as error:
            info = dict(up=False, error=str(error))
        self.d.apply_probe(self.host, info)
        return self.host.up

    def eligible(self):
        """Pending tasks of live jobs that may run on EC2 (the job named it, or only EC2 fits)."""
        types = self.potential_hosts()
        result = []
        for row in self.d.store.q("SELECT t.job, t.spec FROM tasks t JOIN jobs j ON t.job=j.id WHERE t.state='pending' "
                                  "AND j.state IN ('running', 'inputs', 'preflight')"):
            task = Task.from_dict(json.loads(row["spec"]))
            if any(allowed(task, h) for h in types):
                task._job = row["job"]  # transient: the learned estimates' job (Ec2Pool.sizing)
                result.append(task)
        return result

    def on_ec2(self):
        return self.d.store.q("SELECT * FROM tasks WHERE host='ec2' AND (state='running' OR "
                              "(state='pending' AND reason LIKE 'start uncertain:%'))")

    def pending_builds(self, tasks):
        """Include required builds before the provider jobs have been planned, once per key."""
        builds = {t.meta["key"]: t for t in tasks if t.meta.get("kind") == "build" and t.meta.get("key")}
        hosts = self.potential_hosts()
        for key in {key for task in tasks for key in task.inputs if key.startswith("binary:")}:
            if key in builds or self.d.ctx.artifact(key):
                continue
            row = self.d.store.one("SELECT spec FROM recipes WHERE key=?", key)
            if not row:
                continue
            spec = providers.binary(key, json.loads(row["spec"]), self.d.ctx)
            spec["pinned"] = True
            kind = Build()
            spec = kind.validate(spec, self.d.ctx)
            # This is the same recipe the provider will execute; planning does no build.
            for task in kind.plan(SimpleNamespace(spec=spec, state={}), self.d.ctx):
                if any(allowed(task, host) for host in hosts):
                    builds[key] = task
        return list(builds.values())

    def learned_speeds(self):
        """{host name: speed in hosts.toml's frame} for hosts whose learned speed (learn.Model.
        host_speeds, against its reference host) rests on at least `learned_speed_min_keys`
        workload keys. The reference must be a configured host (its configured speed sets the
        frame); with none, nothing is learned. EC2 is one learned host for every type."""
        try:
            reference, speeds = self.d.learner.refresh().host_speeds()
        except Exception as error:  # noqa: BLE001 - sizing falls back to est_h, never fails a tick
            self.d.log(f"learned host speeds: {type(error).__name__}: {error}")
            return {}
        frame = self.d.inv.hosts.get(reference)
        if frame is None:
            return {}
        need = self.opt("learned_speed_min_keys")
        return {name: ratio * frame.speed for name, (ratio, keys) in speeds.items()
                if name != reference and keys is not None and keys >= need and ratio > 0}

    def sizing(self, host, speeds):
        """`hours_of` for estimate/fill_profile on instance type `host`, or None (est_h / speed, as
        before) until EC2's learned speed rests on enough keys. Then a task's work is its learned
        eta on ec2 (measured there: / the type's speed; from other hosts' samples: / learned speed x
        the type's speed), else est_h at that learned rate; its longest case is also its earned
        bound on ec2, else est_h / the type's speed. Configured type speeds are relative to the
        c7g types (1.0) the learned samples ran on."""
        learned = speeds.get("ec2")
        if learned is None:
            return None
        rate = learned * host.speed

        def hours_of(task):
            job = getattr(task, "_job", None)
            if job is None:
                return None
            found = self.d.learned(task, "ec2", job)
            if found.usable:
                work = found.eta_h / (host.speed if found.level == "key@host" else rate)
            elif task.est_h is not None:
                work = task.est_h / rate
            else:
                return None
            if found.bound_h is not None:
                longest = found.bound_h / host.speed
            else:
                longest = task.est_h / host.speed if task.est_h is not None else work
            return work, max(work, longest)
        return hours_of

    def spot_losses(self, name, now=None):
        """Spot losses of type `name` within the last `spot_loss_window_h` hours."""
        now = self.d.clock() if now is None else now
        since = now - self.opt("spot_loss_window_h") * 3600
        return sum(1 for loss in self.d.store.kv_get(LOSSES, []) if loss.get("type") == name and loss.get("t", 0) >= since)

    def steer(self, name):
        """(fallback, note) when `name` lost `spot_loss_limit` spot instances within the window and
        has a configured, priced fallback that has not; else None."""
        limit = self.opt("spot_loss_limit")
        losses = self.spot_losses(name)
        fallback = self.d.inv.instance_type(name).get("fallback")
        if not limit or losses < limit or not fallback or fallback not in self.approved_types():
            return None
        if self.spot_losses(fallback) >= limit:
            return None
        window = self.opt("spot_loss_window_h")
        return fallback, (f"{fallback} preferred over {name}: {losses} spot losses of {name} "
                          f"in the last {window:g} h")

    def worth(self, tasks):
        local = [h for h in self.d.inv.hosts.values() if h.kind != "ec2"]
        only_ec2 = [t for t in tasks if not any(allowed(t, h) for h in local)]
        local_h, _ = self.d.eta()
        builds = self.pending_builds(tasks)
        simulations = [t for t in tasks if t.meta.get("kind") != "build"]
        setup = float(self.cfg.get("setup_h", 0.25))
        memory = sum(t.mem_gb for t in simulations)
        speeds = self.learned_speeds()

        def option(name, host):
            if not all(could_ever_fit(t, host) for t in [*tasks, *builds]):
                return None
            # Memory limits concurrency as well as individual task placement. Scale only
            # thread capacity: a task's own wall time still uses the type's actual speed.
            fraction = min(1.0, host.max_mem_gb / memory) if memory else 1.0
            effective = SimpleNamespace(usable=host.usable * fraction, speed=host.speed, up=host.up)
            hours_of = self.sizing(host, speeds)
            ec2_h, unknown = estimate(simulations, [], [effective], hours_of=hours_of)
            # Builds precede sims; distinct commits are conservatively serialized.
            build_h = sum(t.est_h or 0 for t in builds) / host.speed
            unknown += sum(t.est_h is None for t in builds)
            total = None if ec2_h is None else ec2_h + build_h + setup
            profile = fill_profile(simulations, host, builds, setup, hours_of=hours_of)
            scheduled = profile.pop("schedule_h", None)
            if scheduled is not None:
                # Learned sizing: a task's earned bound may outlast the list schedule of typical etas.
                total = max(scheduled, total) if hours_of is not None and total is not None else scheduled
            return dict(type=name, eta_h=total, est_usd=None if total is None else total * host.price_usd_h,
                        cpus=host.cpus, unknown=unknown, **profile)

        options = [o for o in (option(name, host) for name, host in
                               zip(self.cfg.get("types", []), self.potential_hosts())) if o is not None]
        if not options:
            return False, {}
        costed = [o for o in options if o["est_usd"] is not None]
        if costed:
            limit = min(o["est_usd"] for o in costed) * (1 + float(self.cfg.get("cost_tolerance", 0.10)))
            choice = min((o for o in costed if o["est_usd"] <= limit), key=lambda o: (o["eta_h"], o["cpus"]))
        else:  # no capacity estimate at all: the smallest type that fits
            choice = options[0]
        name, info = self.type_info(choice["type"])
        second, type_note = info.get("fallback"), None
        steered = self.steer(name)
        if steered:
            # Spot losses steer the request to the configured fallback (still approved per launch,
            # still under the budget and dollar checks); the reclaimed type stays its second choice.
            replacement = option(steered[0], self.type_host(steered[0]))
            if replacement is not None:
                choice, second, type_note = replacement, name, steered[1]
                name, info = self.type_info(choice["type"])
        ec2_total, unknown = choice["eta_h"], choice["unknown"]
        learned = speeds.get("ec2")
        estimate_info = dict(instance_type=name, price_usd_h=info.get("spot_usd_h"), local_eta_h=local_h,
                             ec2_eta_h=ec2_total, unknown_estimates=unknown,
                             est_usd=None if choice["est_usd"] is None else round(choice["est_usd"], 2), fallback=second,
                             options=[dict(type=o["type"], eta_h=o["eta_h"],
                                           est_usd=None if o["est_usd"] is None else round(o["est_usd"], 2),
                                           **{k: o[k] for k in ("fill_profile", "fill_mean", "idle_usd")})
                                      for o in options],
                             **{k: choice[k] for k in ("fill_profile", "fill_mean", "idle_usd")},
                             sizing=("est_h" if learned is None else f"learned (ec2 speed {learned:.2f})"),
                             only_ec2_tasks=len(only_ec2), eligible_tasks=len(tasks))
        if type_note:
            estimate_info.update(type_note=type_note, steered_from=second)
        # Results-only mirrors move MBs per task; the price of the next GB says whether it matters.
        transfer = budget_mod.transfer_now(self.d.store, self.cfg, self.d.clock())
        estimate_info.update(transfer_month_gb=round(transfer["month_gb"], 2), transfer_free_gb=transfer["free_gb"],
                             transfer_usd_gb_now=transfer["usd_gb_now"])
        if only_ec2:
            return True, estimate_info
        if local_h is not None and ec2_total is not None and local_h > float(self.cfg.get("suggest_after_h", 4)) \
                and ec2_total < local_h:
            return True, estimate_info
        return False, estimate_info

    # ---------------------------------------------------------------- transitions
    def approve(self, request_id, max_hours, max_usd, instance_type=None):
        if not (math.isfinite(max_hours) and max_hours > 0 and math.isfinite(max_usd) and max_usd > 0):
            raise ValueError("approval needs positive --max-hours and --max-usd")
        request = self.d.store.one("SELECT * FROM approvals WHERE id=?", request_id)
        if request is None:  # accept a job id named in the open request
            for row in self.d.store.q("SELECT * FROM approvals WHERE state='open'"):
                if request_id in json.loads(row["request"]).get("jobs", []):
                    request = row
        if request is None or request["state"] != "open":
            raise ValueError(f"no open EC2 approval request {request_id}")
        try:  # before anything launches; a running instance's cap is already committed
            budget_mod.check(self.budget(), max_usd)
        except budget_mod.BudgetError as error:
            self.d.events.emit("approval-refused", approval=request["id"], max_usd=max_usd, reason=str(error))
            raise
        details = json.loads(request["request"])
        instance_type = instance_type or details["instance_type"]
        grant = dict(instance_type=instance_type, max_hours=max_hours, max_usd=max_usd)
        self.d.store.update("approvals", dict(id=request["id"]), state="granted", grant_=json.dumps(grant),
                            decided=self.d.clock())
        self.d.events.emit("approval-granted", approval=request["id"], **grant)
        self.s.update(state="approved", approval=request["id"], type=instance_type, max_hours=max_hours,
                      max_usd=max_usd)
        if instance_type == details.get("instance_type") and details.get("type_note"):
            # The request preferred a fallback after spot losses: the approval covers both types.
            self.s.update(second_type=details.get("fallback"), type_note=details["type_note"])
        self.launch()

    def launch(self):
        name, info = self.type_info(self.s["type"])
        second = self.s.get("second_type") or info.get("fallback")
        if second not in self.approved_types():
            second = None   # an unpriced or unlisted fallback is never requested
        types = ",".join(filter(None, [name, second if second != name else None]))
        profile = ["--iam-instance-profile", self.cfg["instance_profile"]] if self.cfg.get("instance_profile") else []
        # Hours count from the request: the instance boots (and its shutdown timer starts) during
        # `up`, so labd's clock never starts later than the host's.
        asked = self.d.clock()
        done = self.script("up", "-n", "1", "-t", types, "--hours", str(math.ceil(self.s["max_hours"])), *profile)
        text = done.stdout + done.stderr
        if done.returncode:
            if AUTH.search(text):
                self.s.update(state="blocked-auth")
                self.d.events.emit("ec2-auth-expired", approval=self.s.get("approval"),
                                   reason="AWS login expired or missing: renew it yourself (e.g. `aws sso login`); "
                                          "labd never touches keys or credentials. Then approve again.",
                                   detail=text.strip()[-300:])
            else:
                self.s.update(state="idle")
                self.d.events.emit("ec2-error", approval=self.s.get("approval"), reason=text.strip()[-300:])
            self.save()
            return
        match = re.search(r"\bi-[0-9a-f]+\b", done.stdout)
        launched_type = re.search(r"\blaunched\s+([^\s;]+);", done.stderr)
        if launched_type:
            self.s["type"] = launched_type[1]
        self.s["price_usd_h"] = float(self.type_info(self.s["type"])[1].get("spot_usd_h", 0))
        self.forget_host()
        self.s.pop("s3", None)  # a new instance proves its own S3 access at host-up
        # `launched` (hours and dollars) is the request; the launch timeout counts from `up_returned`,
        # so a slow `up` script never turns a normal launch into "never became ready".
        self.s.update(state="launching", instance=match[0] if match else None, launched=asked,
                      up_returned=self.d.clock(), ip=None)
        self.d.events.emit("ec2-launching", approval=self.s.get("approval"), instance=self.s["instance"],
                           instance_type=self.s["type"], type_note=self.s.get("type_note"))
        self.save()

    def status(self):
        """(rows by instance id, error text or None)."""
        done = self.script("status", timeout=60)
        if done.returncode:
            return None, (done.stdout + done.stderr).strip()
        rows = {}
        for line in done.stdout.splitlines():
            parts = line.split()
            if len(parts) >= 4 and parts[1].startswith("i-"):
                rows[parts[1]] = dict(ip=parts[2], state=parts[3])
        return rows, None

    def ready(self):
        marker = self.cfg.get("ready_file", "/var/tmp/ready")
        if not marker:
            return True
        done = self.d.transports["ec2"].run(f"test -f {marker} && echo ready\n", timeout=20)
        return "ready" in done.stdout

    def cost(self, cap_h=None):
        elapsed_h = (self.d.clock() - self.s.get("launched", self.d.clock())) / 3600
        if cap_h is not None:
            elapsed_h = min(elapsed_h, cap_h)
        _, info = self.type_info(self.s.get("type"))
        return elapsed_h, elapsed_h * float(info.get("spot_usd_h", 0))

    def down(self, reason):
        """Every down here is one labd decided (limit, drain, launch timeout, a retry of one): fetch
        each task's results and newest checkpoint while the host is up, terminate it, then requeue
        each task blameless, at home when it can resume there (home_spec), else on its EC2 spec
        (resuming from S3 or home's checkpoint on the next instance) with an `ec2-down-stays`."""
        fetched = set()
        for row in self.on_ec2():
            try:
                self.d.fetch_task(row)  # results and each run's newest checkpoint, compressed
                fetched.add((row["job"], row["name"]))
            except Exception as error:  # noqa: BLE001
                self.d.events.emit("ec2-error", task=row["name"], job=row["job"], reason=f"fetch before down: {error}")
        done = self.script("down", timeout=300)
        hours, usd = self.cost()
        if done.returncode:
            auth = bool(AUTH.search(done.stdout + done.stderr))
            self.s.update(state="down-failed", down_reason=reason)
            self.d.events.emit("ec2-down-failed", reason=reason, auth_expired=auth,
                               detail=(done.stdout + done.stderr).strip()[-300:],
                               action="instance may still be up: renew the AWS login and run scripts/aws-graviton.sh down")
            self.save()
            return False
        self.d.drop_stages(host="ec2", reason=f"ec2 down: {reason}")
        if self.host is not None:
            self.host.up = False  # terminated: task_lost must not fetch from it again
        for row in self.on_ec2():
            key = (row["job"], row["name"])
            found, why = self.home_spec(row, key in fetched)
            note = f"ec2 down: {reason}"
            if found is None:
                self.d.task_lost(row, note, blameless=True, outcome="lost")
                self.d.events.emit("ec2-down-stays", job=key[0], task=key[1], reason=reason,
                                   why=f"stays EC2-only: {why}")
                continue
            home, minute = found
            self.d.task_lost(row, f"{note}; home from minute {minute:g}", blameless=True, outcome="lost")
            # The tail move's spec swap (move_one): the same commit's native binary, resume argv.
            home.argv = home.resume_argv
            self.d.store.update("tasks", dict(job=key[0], name=key[1]), spec=json.dumps(home.to_dict()))
            self.d.events.emit("ec2-down-home", job=key[0], task=key[1], reason=reason, from_minute=minute)
        self.forget_host()
        self.host = None
        self.ended(reason, hours, usd)
        self.d.events.emit("host-down", host="ec2", reason=reason, instance=self.s.get("instance"),
                           hours=round(hours, 3), est_usd=round(usd, 2))
        self.s = dict(state="idle", last=dict(reason=reason, hours=hours, usd=usd))
        self.save()
        return True

    def home_spec(self, row, fetched):
        """((home task, checkpoint minute), None) when a task leaving a downed instance can resume
        at home, else (None, why): its fetch succeeded, it has a resume command and a native
        binary recipe (Daemon.home_task), some local host could ever run it, and home holds a
        complete checkpoint for every unfinished run (tail_progress on the home task, the tail
        move's own check after its fetch)."""
        if not fetched:
            return None, "the fetch before the down failed"
        task = Task.from_dict(json.loads(row["spec"]))
        if not task.resume_argv:
            return None, "no resume command"
        home = self.d.home_task(task)
        if home is None:
            return None, "no native binary recipe"
        local = [h for h in self.d.inv.hosts.values() if h.kind != "ec2"]
        if not any(allowed(home, h) and could_ever_fit(home, h) for h in local):
            return None, "no local host could ever run it"
        try:
            progress = tail_progress(home)
        except (OSError, ValueError, KeyError, TypeError) as error:
            return None, f"checkpoint at home: {type(error).__name__}: {error}"
        if progress is None:
            return None, "no complete checkpoint at home for every unfinished run"
        return (home, progress[2]), None

    def forget_host(self):
        """A new instance has none of the last one's uploads: drop the persistent upload marks
        and the tools cache for `ec2` (launch 2 of 2026-10-10 found no source archive)."""
        self.d.store.x("DELETE FROM kv WHERE key LIKE 'uploaded:ec2:%'")
        self.d.tools.discard("ec2")

    def open_request(self, details):
        request_id = f"ec2-{secrets.token_hex(3)}"
        self.d.store.x("INSERT INTO approvals(id, kind, state, request, created) VALUES(?, 'ec2', 'open', ?, ?)",
                       request_id, json.dumps(details), self.d.clock())
        self.s.update(state="approval-needed", approval=request_id)
        self.d.events.emit("approval-needed", approval=request_id,
                           command=f"lab approve ec2 {request_id} --max-hours H --max-usd D",
                           budget_left_usd=round(self.budget()["remaining"], 2), **details)
        self.save()

    # ---------------------------------------------------------------- tail moves
    # A move is a per-task plan (review finding 3): a destination admitted by schedule()'s own
    # reservation rules, a capacity claim held from the decision until the task starts there, a
    # complete checkpoint validated before the EC2 copy stops and again at home before the start,
    # the native binary already cached, and a conservative benefit for the plan above
    # `tail_min_benefit_usd`. Plans are the k longest EC2 tasks: only moving the longest work
    # drains the instance earlier, so a prefix of the tasks sorted by time left is the only
    # set whose move can save billed time.
    def claimed(self):
        """(job, task) of every claim: schedule() leaves these tasks to keep_claims."""
        return {(c["job"], c["name"]) for c in self.claims.values()}

    def claim(self, job, home, host, group):
        self.claims[f"{job}/{home.name}"] = dict(job=job, name=home.name, host=host.name, group=group,
                                                 task=home.to_dict(), since=self.d.clock())
        self.d.store.kv_set(CLAIMS, self.claims)

    def release(self, job, name, why=None):
        claim = self.claims.pop(f"{job}/{name}", None)
        if claim is None:
            return
        self.d.store.kv_set(CLAIMS, self.claims)
        if why:
            self.d.events.emit("tail-claim-released", job=job, task=name, host=claim["host"], reason=why)

    def charge_claims(self, usage, skip=None):
        """Charge each claim's room on its host from the decision until its task starts there:
        still running on EC2 through the stop and fetch, then pending. A task staging, running on
        the claim's host, or start-uncertain is charged already; `skip` (job, task) is left out."""
        for claim in self.claims.values():
            key = (claim["job"], claim["name"])
            if key == skip or key in self.d.staging or claim["host"] not in usage:
                continue
            row = self.d.store.one("SELECT state, host, reason FROM tasks WHERE job=? AND name=?", *key)
            if row is None or row["state"] not in ("pending", "running"):
                continue
            if row["state"] == "running" and row["host"] == claim["host"]:
                continue
            if row["state"] == "pending" and (row["reason"] or "").startswith("start uncertain:"):
                continue
            usage[claim["host"]].add(Task.from_dict(claim["task"]), decode_group(claim["group"]))

    def keep_claims(self):
        """Every tick: start a claimed task on its host once it fits there (its own claim left
        out), release claims whose task started, ended or left, and drop expired ones (the task
        then waits for normal placement)."""
        if not self.claims:
            return
        now = self.d.clock()
        for claim in list(self.claims.values()):
            key = (claim["job"], claim["name"])
            where = dict(job=key[0], name=key[1])
            row = self.d.store.one("SELECT t.*, j.state AS job_state FROM tasks t JOIN jobs j ON j.id=t.job "
                                   "WHERE t.job=? AND t.name=?", *key)
            if row is None or row["job_state"] != "running":
                self.release(*key, "job not running")
                continue
            if key in self.d.staging or (row["reason"] or "").startswith("start uncertain:"):
                continue
            if row["state"] == "running":
                self.release(*key, None if row["host"] == claim["host"] else f"started on {row['host']}")
                continue
            if row["state"] != "pending":
                self.release(*key, f"task {row['state']}")
                continue
            if now - claim["since"] > self.opt("tail_claim_ttl_min") * 60:
                self.release(*key, "expired: not started within tail_claim_ttl_min")
                self.d.store.update("tasks", where, reason="requeued: EC2 tail move claim expired")
                continue
            host = self.d.host(claim["host"])
            waiting = f"EC2 tail move: waiting to start on {claim['host']} (room claimed)"
            if host is None or not host.up or (host.kind != "local" and self.d.backing_off(host.name)):
                self.d.store.update("tasks", where, reason=waiting)
                continue
            task = Task.from_dict(json.loads(row["spec"]))
            usage = self.d.usage(skip_claim=key)
            group = fits(task, host, usage[host.name], mem_available_gb() if host.kind == "local" else None)
            if group is None:
                self.d.store.update("tasks", where, reason=waiting)
                continue
            self.d.launch(row, task, host, group)
            state = self.d.store.one("SELECT state FROM tasks WHERE job=? AND name=?", *key)["state"]
            if state == "running":
                self.release(*key)
            elif state != "pending":
                self.release(*key, f"launch: task {state}")

    def move_tail(self, pending):
        rows = self.on_ec2()
        charged = sum(Task.from_dict(json.loads(r["spec"])).threads for r in rows)
        # Cheap pre-filter only; the benefit rule in tail_plan decides.
        if (pending or not rows or not self.host or not self.host.up
                or charged > self.opt("tail_fraction") * self.host.usable):
            if self.s.pop("tail_since", None) is not None:
                self.save()
            return
        now = self.d.clock()
        if "tail_since" not in self.s:
            self.s["tail_since"] = now
            self.save()
        if now - self.s["tail_since"] < self.opt("tail_hold_min") * 60:
            return
        # Progress reads the mirror the background fetches keep; each stop fetches once more.
        if not self.d._due("ec2-tail-check", self.opt("tail_check_s")):
            return
        last = self.s.get("tail_last")
        if last is not None and now - last < self.opt("tail_instance_cooldown_min") * 60:
            return
        self.d.local_load()
        plan = self.tail_plan(rows, now)
        summary = {k: v for k, v in plan.items() if k != "moves"}
        summary["moves"] = [f"{m['row']['job']}/{m['row']['name']} -> {m['host'].name}" for m in plan["moves"]]
        self.d.store.kv_set("ec2-tail-plan", summary)
        if plan["moves"]:
            self.run_plan(plan, now)

    def ec2_left(self, row, task, seen, now):
        """Hours an EC2 task still runs (the drain side): its learned eta on ec2 when usable,
        else its checkpointed progress at est_h and the type's speed, else est_h from its start;
        None when nothing is known (then no plan can show billed time saved)."""
        speed = self.host.speed or 1.0
        if row["state"] != "running" or row["started"] is None:
            return task.est_h / speed if task.est_h else None
        elapsed_h = (now - row["started"] - frozen_seconds(row, now)) / 3600
        execution = None
        if row["exec_id"] is not None:
            execution = self.d.store.one("SELECT progress_start FROM executions WHERE id=?", row["exec_id"])
        try:
            found = self.d.learned(task, self.host, row["job"], running=execution or True)
        except Exception as error:  # noqa: BLE001 - an odd row falls back to est_h
            self.d.log(f"tail eta {row['job']}/{row['name']}: {type(error).__name__}: {error}")
            found = None
        if found is not None and found.usable:
            return max(0.0, found.eta_h if found.from_now else found.eta_h - elapsed_h)
        if not task.est_h or task.est_h <= 0:
            return None
        try:
            progress = tail_progress(task, seen)
        except (OSError, ValueError, KeyError, TypeError):
            progress = None
        if progress is not None:
            return progress[0] * task.est_h / speed
        return max(0.0, task.est_h / speed - elapsed_h)

    def limit_left_h(self):
        """Hours until the approval's hour (hour_limit) or dollar limit downs the instance anyway."""
        hours, usd = self.cost()
        usd += self.transfer_usd()
        left = [self.hour_limit() - hours]
        if self.host.price_usd_h > 0:
            left.append((float(self.s.get("max_usd", math.inf)) - usd) / self.host.price_usd_h)
        return max(0.0, min(left))

    def local_thread_usd(self):
        value = self.opt("tail_local_usd_thread_h")
        return value if value is not None else self.host.price_usd_h / max(1, self.host.cpus)

    def dest_hours(self, home, host, job, fraction, speeds):
        """Pessimistic wall hours for `fraction` of the task's work on `host`: est_h at the slower
        of its configured and learned speed, raised to its earned bound there (which covers the
        minutes from home's own checkpoint)."""
        speed = min(host.speed, speeds.get(host.name, host.speed)) or 1.0
        hours = fraction * home.est_h / speed
        try:
            bound = self.d.learned(home, host, job).bound_h
        except Exception:  # noqa: BLE001
            bound = None
        return max(hours, bound) if bound is not None else hours

    def dest_expected_h(self, home, host, job, fraction, speeds):
        """Typical wall hours for `fraction` of the task's work on `host` (the delay guard): its
        learned eta there when usable, else est_h at the learned or configured speed."""
        try:
            found = self.d.learned(home, host, job)
        except Exception:  # noqa: BLE001 - an odd row falls back to est_h
            found = None
        if found is not None and found.usable and not found.from_now:
            return fraction * found.eta_h
        return fraction * home.est_h / (speeds.get(host.name, host.speed) or 1.0)

    def destination(self, home, job, fraction, usage, live_mem, now, speeds):
        """((host, group, wall hours there), None) for the first local host, most free threads
        first, where the task fits now and delays no reserved start of the last schedule pass
        (schedule()'s own EASY rules: late_reservations, then Daemon.backfill_group); else
        (None, why)."""
        why = "no local host has room"
        candidates = sorted((h for h in self.d.hosts() if h.kind != "ec2" and h.up),
                            key=lambda h: h.usable - usage[h.name].threads -
                            (h.external_threads if h.external_load else 0), reverse=True)
        for host in candidates:
            if host.kind != "local" and self.d.backing_off(host.name):
                continue
            memory = live_mem if host.kind == "local" else None
            group = fits(home, host, usage[host.name], memory)
            if group is None:
                continue
            span = self.dest_hours(home, host, job, fraction, speeds)
            late = late_reservations(self.d.reservations.get(host.name, ()), span, now)
            if late:
                ends = self.d.running_ends(host, now)
                group, blockers = self.d.backfill_group(home, host, usage[host.name], group, late,
                                                        usage[host.name], ends, memory)
                if blockers:
                    why = f"{host.name}: would delay the reserved start of {blockers[0].name}"
                    continue
            return (host, group, span), None
        return None, why

    def waiting_threads(self):
        """{host: threads} of waiting local work that could take a move's room there: pending
        tasks of running jobs, not paused, quick, claimed, staging or behind their deps."""
        demand, states = {}, {}
        hosts = [h for h in self.d.hosts() if h.kind != "ec2"]
        claimed = self.claimed()
        for row in self.d.store.q("SELECT t.job, t.name, t.spec, t.reason, j.spec AS js FROM tasks t "
                                  "JOIN jobs j ON j.id=t.job WHERE t.state='pending' AND j.state='running'"):
            key = (row["job"], row["name"])
            if key in claimed or key in self.d.staging or (row["reason"] or "").startswith("start uncertain:"):
                continue
            task = Task.from_dict(json.loads(row["spec"]))
            spec = json.loads(row["js"] or "{}")
            if task.quick or spec.get("quick") or spec.get("paused"):
                continue
            if task.deps:
                if row["job"] not in states:
                    states[row["job"]] = {r["name"]: r["state"] for r in self.d.store.q(
                        "SELECT name, state FROM tasks WHERE job=?", row["job"])}
                if any(states[row["job"]].get(dep) != "done" for dep in task.deps):
                    continue
            for host in hosts:
                if allowed(task, host) and could_ever_fit(task, host):
                    demand[host.name] = demand.get(host.name, 0) + task.threads
        return demand

    def plan_step(self, entry, now, speeds, usage, live_mem, moved_at):
        """One task's move (dict) or (None, why): running, resumable, out of its cooldown, a
        validated checkpoint for every unfinished run, a reservation-safe destination with
        room, and the native binary cached (else its build is requested and the task stays)."""
        row, task = entry["row"], entry["task"]
        if row["state"] != "running":
            return None, "not running yet"
        job = self.d.store.one("SELECT state FROM jobs WHERE id=?", row["job"])
        if job is None or job["state"] != "running":
            return None, "job not running"
        if not task.resume_argv:
            return None, "no resume command"
        if not task.est_h or task.est_h <= 0:
            return None, "no est_h"
        last = moved_at.get(f"{row['job']}/{row['name']}")
        if last is not None and now - last < self.opt("tail_task_cooldown_h") * 3600:
            return None, "moved within tail_task_cooldown_h"
        try:
            progress = tail_progress(task, entry["seen"])
        except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
            return None, f"progress: {error}"
        if progress is None:
            return None, "no validated complete checkpoint"
        left, replay, minute = progress
        home = self.d.home_task(task)
        if home is None:
            return None, "no native binary recipe"
        found, why = self.destination(home, row["job"], left + replay, usage, live_mem, now, speeds)
        if found is None:
            return None, why
        try:
            ready = [self.d.ensure_input(k, row["job"]) for k in home.inputs]
        except SpecError as error:
            return None, f"native input: {error}"
        if not all(ready):
            return None, "native binary not cached yet (building)"
        host, group, span = found
        # Speed first (Wrysk): a move that saves money but makes the result later stays put. Typical
        # times on both sides; the pessimistic ones above are for cost, not for this comparison.
        expect = self.dest_expected_h(home, host, row["job"], left + replay, speeds)
        if expect > entry["left_h"] * (1 + self.opt("tail_max_delay_frac")):
            return None, f"would finish later at home ({expect:.2f} h there vs {entry['left_h']:.2f} h left on EC2)"
        return dict(row=row, task=task, home=home, host=host, group=group, span_h=span, minute=minute,
                    left_h=entry["left_h"], replay_h=span * replay / (left + replay) if left + replay > 0 else 0.0,
                    est_h_saved=max(0.0, left - replay) * task.est_h / (self.host.speed or 1.0)), None

    def tail_plan(self, rows, now):
        """The best plan: dict(moves=[step...], benefit_usd, saved_h, cost_usd), or moves=[] and
        why. For the k longest EC2 tasks (by time left):

          benefit = price x (drain(all) - drain(the rest)) - sum over the k of
                    (transfer + replay + displaced)

        drain(set) = min(the longest time left in set, time to the approval's limits): only the
        marginal drain is billed time saved. Each move's costs, all on the pessimistic side:
          transfer  = the fetch's GB (home's largest complete checkpoint per unfinished run, else
                      tail_ckpt_gb) at this month's marginal egress price;
          replay    = threads x destination hours since the checkpoint x the local thread value;
          displaced = min(threads, waiting threads that could run there) x destination hours x
                      the local thread value.
        EC2 time left is the learned eta (ec2_left); destination hours are dest_hours."""
        speeds = self.learned_speeds()
        entries = []
        for row in rows:
            task = Task.from_dict(json.loads(row["spec"]))
            seen = self.d.store.kv_get(f"ckptseen:{row['job']}:{row['name']}", {})
            left = self.ec2_left(row, task, seen, now)
            if left is None:
                return dict(t=now, moves=[], why=f"{row['job']}/{row['name']}: EC2 time left unknown")
            entries.append(dict(left_h=left, row=row, task=task, seen=seen))
        entries.sort(key=lambda e: -e["left_h"])
        limit_h = self.limit_left_h()
        lefts = [e["left_h"] for e in entries]

        def drain(values):
            return min(max(values, default=0.0), limit_h)

        usage, live_mem = self.d.usage(), mem_available_gb()
        waiting = self.waiting_threads()
        moved_at = self.d.store.kv_get(MOVES, {})
        local_usd, price = self.local_thread_usd(), self.host.price_usd_h
        egress = budget_mod.egress_config(self.cfg)
        month_gb = budget_mod.transfer_now(self.d.store, self.cfg, now)["month_gb"]
        steps, cost, best, top, why = [], 0.0, None, None, None
        for index, entry in enumerate(entries):
            step, why = self.plan_step(entry, now, speeds, usage, live_mem, moved_at)
            if step is None:
                why = f"{entry['row']['job']}/{entry['row']['name']}: {why}"
                break
            home, host = step["home"], step["host"]
            usage[host.name].add(home, step["group"])
            if host.kind == "local":
                live_mem -= home.mem_gb
            gb = fetch_gb(entry["task"], self.opt("tail_ckpt_gb"))
            displaced = min(home.threads, waiting.get(host.name, 0))
            waiting[host.name] = waiting.get(host.name, 0) - displaced
            step.update(transfer_usd=egress_usd(month_gb, gb, egress), fetch_gb=gb,
                        replay_usd=home.threads * step["replay_h"] * local_usd,
                        displaced_usd=displaced * step["span_h"] * local_usd,
                        drain_saved_h=drain(lefts[index:]) - drain(lefts[index + 1:]))
            month_gb += gb
            step["cost_usd"] = step["transfer_usd"] + step["replay_usd"] + step["displaced_usd"]
            cost += step["cost_usd"]
            saved_h = drain(lefts) - drain(lefts[index + 1:])
            steps.append(step)
            option = dict(count=len(steps), benefit_usd=saved_h * price - cost, saved_h=saved_h, cost_usd=cost)
            if top is None or option["benefit_usd"] > top["benefit_usd"]:
                top = option
            if option["benefit_usd"] > self.opt("tail_min_benefit_usd") and (
                    best is None or option["benefit_usd"] > best["benefit_usd"]):
                best = option
        if best is None:
            note = why or "no prefix saves more billed time than it costs"
            if top is not None:
                note += (f"; best of {top['count']}: saves {top['saved_h']:.2f} h for ${top['cost_usd']:.2f}, "
                         f"benefit ${top['benefit_usd']:.2f}")
            return dict(t=now, moves=[], why=note)
        count = best.pop("count")
        return dict(t=now, moves=steps[:count], **best)

    def run_plan(self, plan, now):
        """Claim every move's room, then stop, fetch, check and start each in turn; a failure
        releases the rest. The instance cooldown starts once a move happened."""
        steps = plan["moves"]
        for step in steps:
            self.claim(step["row"]["job"], step["home"], step["host"], step["group"])
        self.d.events.emit("tail-plan", moves=[f"{s['row']['job']}/{s['row']['name']}:{s['host'].name}" for s in steps],
                           benefit_usd=round(plan["benefit_usd"], 4), saved_h=round(plan["saved_h"], 4),
                           cost_usd=round(plan["cost_usd"], 4))
        moved = 0
        for index, step in enumerate(steps):
            if not self.move_one(step, now):
                for rest in steps[index + 1:]:
                    self.release(rest["row"]["job"], rest["row"]["name"], "plan stopped: an earlier move failed")
                break
            moved += 1
        if moved:
            self.s["tail_last"] = now
            self.save()

    def move_one(self, step, now):
        row, task, home, host, group = step["row"], step["task"], step["home"], step["host"], step["group"]
        key = (row["job"], row["name"])
        current = self.d.store.one("SELECT t.* FROM tasks t JOIN jobs j ON j.id=t.job WHERE t.job=? AND t.name=? "
                                   "AND t.state='running' AND t.host='ec2' AND j.state='running'", *key)
        if current is None:
            self.release(*key, "no longer running on ec2")
            return False
        if not self.d.task_lost(current, "EC2 tail move", replacement=home):
            reason = "EC2 tail move aborted: stop or fetch failed"
            self.release(*key, reason)
            self.d.events.emit("tail-move-aborted", job=key[0], task=key[1], host=host.name, reason=reason)
            return False
        # The fetch brought each run's newest checkpoint: validate at home before starting here.
        try:
            latest = tail_progress(home)
        except (OSError, ValueError, KeyError, TypeError):
            latest = None
        if latest is None:
            task.argv = task.resume_argv
            reason = "EC2 tail move aborted: no complete checkpoint at home after the fetch"
            self.d.store.update("tasks", dict(job=key[0], name=key[1]), spec=json.dumps(task.to_dict()),
                                reason=f"requeued: {reason}")
            self.release(*key, reason)
            self.d.events.emit("tail-move-aborted", job=key[0], task=key[1], host=host.name, reason=reason)
            return False
        moved = self.d.store.one("SELECT * FROM tasks WHERE job=? AND name=?", *key)
        started = self.d.launch(moved, home, host, group)
        state = self.d.store.one("SELECT state FROM tasks WHERE job=? AND name=?", *key)["state"]
        if state == "running":
            self.release(*key)
        elif state != "pending":
            self.release(*key, f"launch: task {state}")
        saved_h = max(0.0, latest[0] - latest[1]) * task.est_h / (self.host.speed or 1.0)
        usd_saved = step["drain_saved_h"] * self.host.price_usd_h
        self.d.events.emit("tail-moved", job=key[0], task=key[1], host=host.name, from_minute=latest[2],
                           est_h_saved=saved_h, usd_saved=usd_saved, started=bool(started),
                           dest_h=round(step["span_h"], 4), cost_usd=round(step["cost_usd"], 4))
        summary = self.d.store.kv_get("ec2-tail", dict(moved=0, est_h_saved=0, usd_saved=0))
        summary.update(moved=summary["moved"] + 1, est_h_saved=summary["est_h_saved"] + saved_h,
                       usd_saved=summary["usd_saved"] + usd_saved)
        self.d.store.kv_set("ec2-tail", summary)
        moves = self.d.store.kv_get(MOVES, {})
        moves = {k: t for k, t in moves.items() if now - t < self.opt("tail_task_cooldown_h") * 3600}
        moves[f"{key[0]}/{key[1]}"] = now
        self.d.store.kv_set(MOVES, moves)
        return True

    def reconcile(self):
        """At start: a launched instance labd knows about is resumed; unknown tagged hosts
        are reported, not killed (they may be someone's manual session)."""
        if not self.cfg or self.s.get("state") not in ("launching", "up", "down-failed"):
            return
        rows, error = self.status()
        if rows is None:
            self.d.events.emit("ec2-error", reason=f"status at start failed: {error}")
            return
        if self.s.get("instance") not in rows and self.s["state"] != "down-failed":
            # When it went is unknown: charge up to now, at most its own shutdown timer.
            hours, usd = self.cost(cap_h=math.ceil(self.s.get("max_hours") or 0) or None)
            self.ended("instance gone while labd was down", hours, usd)
            self.d.events.emit("host-down", host="ec2", reason="instance gone while labd was down",
                               instance=self.s.get("instance"), hours=round(hours, 3), est_usd=round(usd, 2))
            self.d.drop_stages(host="ec2", reason="ec2 instance gone")
            for row in self.on_ec2():
                self.d.task_lost(row, "ec2 instance gone")
            self.s = dict(state="idle")
            self.save()
        elif self.host and self.s["state"] == "up":
            if self.probe_host() and "s3" not in self.s:
                self.probe_s3()
        for instance in rows:
            if instance != self.s.get("instance"):
                self.d.events.emit("ec2-orphan", instance=instance, reason="tagged host labd did not launch")

    def record_loss(self):
        """Remember a spot loss by type for the window that steers the next request (`steer`)."""
        now = self.d.clock()
        keep = max(self.opt("spot_loss_window_h"), 24 * 7) * 3600
        losses = [loss for loss in self.d.store.kv_get(LOSSES, []) if loss.get("t", 0) >= now - keep]
        losses.append(dict(t=now, type=self.s.get("type"), instance=self.s.get("instance")))
        self.d.store.kv_set(LOSSES, losses[-200:])

    def tick(self):
        if not self.cfg:
            return
        self.keep_claims()
        state = self.s.get("state", "idle")
        if state == "down-failed":
            if self.d._due("ec2-down-retry", 60):
                self.down(self.s.get("down_reason", "retry"))
            return
        if state in ("launching", "up"):
            hours, usd = self.cost()
            usd += self.transfer_usd()  # the approval's dollar cap covers what its transfers cost too
            if hours >= self.hour_limit() or usd >= self.s["max_usd"]:
                self.d.events.emit("ec2-limit", hours=round(hours, 3), est_usd=round(usd, 2),
                                   max_hours=self.s["max_hours"], max_usd=self.s["max_usd"],
                                   limit_h=round(self.hour_limit(), 4))
                self.down("limit reached")
                return
        tasks = self.eligible()
        if state == "idle":
            if tasks:
                worth, details = self.worth(tasks)
                if worth:
                    details["jobs"] = sorted({r["job"] for r in self.d.store.q(
                        "SELECT DISTINCT t.job FROM tasks t JOIN jobs j ON t.job=j.id WHERE t.state='pending' "
                        "AND j.state IN ('running','inputs','preflight')")})
                    self.open_request(details)
        elif state == "approval-needed":
            if not tasks:
                self.d.store.update("approvals", dict(id=self.s["approval"]), state="withdrawn", decided=self.d.clock())
                self.d.events.emit("approval-withdrawn", approval=self.s["approval"], reason="no eligible tasks left")
                self.s = dict(state="idle")
                self.save()
        elif state == "launching":
            if not self.d._due("ec2-status", float(self.cfg.get("status_s", 20))):
                return
            rows, error = self.status()
            row = (rows or {}).get(self.s.get("instance"))
            if row and row["state"] == "running" and row["ip"] not in ("None", ""):
                self.s["ip"] = row["ip"]
                self.host = self.make_host(row["ip"])
                if not self.ready() or not self.probe_host():
                    self.host = None
                    return
                self.s["state"] = "up"
                self.save()
                self.d.events.emit("host-up", host="ec2", instance=self.s.get("instance"), ip=row["ip"])
                self.probe_s3()
            elif self.d.clock() - self.s.get("up_returned", self.s.get("launched", 0)) > \
                    float(self.cfg.get("launch_timeout_s", 900)):
                self.down("instance never became ready")
        elif state == "up":
            if self.host and self.d._due("probe:ec2", self.d.inv.get("probe_s", 300)):
                self.probe_host()
            self.move_tail(tasks)
            tasks = self.eligible()
            if not tasks and not self.on_ec2():
                self.down("queue drained")
                return
            if self.d._due("ec2-status", float(self.cfg.get("status_s", 60))):
                rows, error = self.status()
                if rows is not None and self.s.get("instance") not in rows:
                    hours, usd = self.cost()
                    self.ended("spot loss", hours, usd)
                    self.record_loss()
                    self.d.events.emit("host-down", host="ec2", reason="spot loss", instance=self.s.get("instance"),
                                       instance_type=self.s.get("type"), hours=round(hours, 3), est_usd=round(usd, 2))
                    self.d.drop_stages(host="ec2", reason="spot loss")
                    for row in self.on_ec2():
                        self.d.task_lost(row, "spot loss", blameless=True)
                    self.host = None
                    self.s = dict(state="idle")
                    self.save()
