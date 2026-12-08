"""Which owned hosts could ever run a job's tasks, why the others cannot, and where it would start now
(LAB-PORTABLE, LAB-GATE).

Wrysk, 2026-12-07: "THIS IS A REALLY BIG PROBLEM AND I KEEP ASKING AND MAKING RULES LIEK STOP CONFINING
JOBS TO A SINGLE MACHINE". `lab submit` (labkit/cli.py submit_gate) refuses a job a task of which, not a
timing, can run on one owned host only because of its spec (a memory or thread ask larger than the other
hosts, `local_only`, local paths its argv or scripts name, `hosts`, a named card, a card's memory, a
hidden window), naming the cause per other host and the change that fixes it. `confine = "allow"` with
`why = "<reason>"` accepts it; `lab status` shows the note beside the job. Placement itself is labd's
(labkit/hosts.py, gpuguard.py): this only reads the same static rules, with the whole host free.

Hosts as labd last saw them (`live_hosts`): an ssh host's last probe in the store (up, L3 groups, the
tools it found). A host labd has never probed is assumed to have labd's toolchain, nextest and Godot (it
is bootstrapped; labd still places by what its probe finds). A tool a probed host lacks is the host's
state, not the spec's: it is a note at submit, never a refusal (`lab bootstrap HOST` fixes it). Not
counted: EC2 (paid, opt-in by name), disabled hosts, hosts that take only jobs naming them, a timing
job's tasks (`timing`, `same_host`) and a tree job's `home` step (the desktop by design).

Sizing traps (`sizing_refusals`): an `l3` task larger than any group of the hosts that could run it
leaves room for outside load (`[lab] l3_headroom_threads`, default 2: a 14-thread task on the desktop's
14-thread groups never starts once anything else runs there, 2026-12-02), and a quick task longer than
the quick lane's time cap or wider than its pool.

Card checks (`card_check_refusals`, LAB-OVERRUN; the owner, 2026-12-07: never hold cards for hours with a
check): a cargo-test or command job that runs a whole workspace test suite (`cargo test` / `cargo nextest
run` with `--workspace`/`--all`, or with no `-p`) while asking for a card is refused, with the fix: the
device tests as their own job limited with `-p` and `--lib --tests` (scripts/merge-checks/submit.py splits
them so), the rest with no card. A cargo-test job asking for a card with est_h above [lab]
gpu_check_max_h (default 1) is refused unless it says confine = "allow" with a why, or is a timing.

`placement` answers where and when a submitted task group starts, from the running tasks and their ends.
"""

from dataclasses import replace
from pathlib import Path
import time

from . import toolchain
from .core import gpu_lane
from .gpuguard import (FALLBACK_FROM, FALLBACK_LANES, LANE_VRAM_GB, DEFAULT_VRAM_GB, any_card, in_timing_job,
                       segments, strip_comments)
from .hosts import (Usage, allowed, could_ever_fit, cpu_host_order, local_need, missing_tools, shares_lane,
                    task_tools)
from .hosts import fits as fits_now

ASSUMED_REMOTE = (toolchain.NEXTEST_TOOL, toolchain.GODOT_TOOL)
ANY_CARD_LANES = (FALLBACK_FROM, *FALLBACK_LANES)   # the order labd tries (gpuguard any_card)
RESERVE_GB = 3   # labd keeps this free on a card beside the declared peaks
L3_HEADROOM = 2  # [lab] l3_headroom_threads: group threads an l3 task leaves for outside load
GPU_CHECK_MAX_H = 1   # [lab] gpu_check_max_h: the longest est_h a cargo-test may hold a card for


def owned(hosts):
    return [h for h in hosts if h.kind != "ec2" and h.enabled and h.auto_place]


def live_hosts(hosts, probe_of):
    """Copies of `hosts` as labd last saw them: `probe_of(name)` is the store's `host:NAME` record (the
    daemon's last probe of an ssh host) or None. A probed host gets its up state, its L3 groups and the
    tools the probe found; one never probed keeps `probed_tools` None (assumed at submit)."""
    seen = []
    for host in hosts:
        host = replace(host)
        info = probe_of(host.name) if host.kind == "ssh" else None
        if info:
            host.up = bool(info.get("up"))
            if host.up:
                if info.get("groups"):
                    host.groups = sorted(info["groups"])
                    host.cpus = sum(map(len, host.groups))
                host.probed_tools = toolchain.probe_tools(info)
        seen.append(host)
    return seen


def assume_tools(task, host, always=False):
    """An ssh host as labd will see it once probed: with labd's toolchain, nextest and Godot. Only for a
    host never probed (`probed_tools` None), unless `always`."""
    if host.kind != "ssh" or (host.probed_tools is not None and not always):
        return host
    have = {t for t in task_tools(task) if toolchain.is_toolchain_tool(t) or t in ASSUMED_REMOTE}
    return replace(host, probed_tools=sorted(set(host.probed_tools or ()) | have))


def card_lanes(task, host):
    """The lanes of `host` the task could be given: its named lane, or for an any-card task every card
    labd may give it (gpuguard any_card) whose memory holds its declared peak and the reserve."""
    if not task.gpu:
        return [None]
    if not any_card(task):
        return [gpu_lane(task.gpu)] if gpu_lane(task.gpu) in host.gpu_names else []
    lanes = []
    for lane in ANY_CARD_LANES:
        if lane not in host.gpu_names:
            continue
        size = LANE_VRAM_GB.get(lane)
        vram = task.vram_gb if task.vram_gb else (None if lane == "5090" else DEFAULT_VRAM_GB)
        if size is not None and vram is not None and vram + RESERVE_GB > size:
            continue
        if task.gpu_share and not shares_lane(host, lane) and lane != "5080":
            continue
        lanes.append(lane)
    return lanes


def on_lane(task, lane):
    """The task as labd would run it on `lane` (None: no card); a guarded lane gets labd's default peak
    when the task declared none (gpuguard DEFAULT_VRAM_GB)."""
    if lane is None:
        return task
    return replace(task, gpu=lane, gpu_share=task.gpu_share and lane != "5080",
                   vram_gb=task.vram_gb or (None if lane == "5090" else DEFAULT_VRAM_GB))


def fits(task, host, assume=False):
    host = assume_tools(task, host, assume)
    for lane in card_lanes(task, host):
        if could_ever_fit(on_lane(task, lane), host):
            return True
    return False


def why_not(task, host, assume=False):
    """One short reason the task can never run on `host` (the whole host free)."""
    host = assume_tools(task, host, assume)
    if task.hosts and not allowed(task, host):
        return "the spec's hosts leave it out"
    need = local_need(task)
    if need and host.kind != "local":
        stray = (task.meta.get("portable") or {}).get("stray") or []
        return need + (f" ({', '.join(stray[:3])})" if stray and need.startswith("local files") else "")
    if task.arch and task.arch != host.arch:
        return f"arch {task.arch}"
    gap = missing_tools(task, host)
    if gap:
        return "no " + ", ".join(toolchain.tool_label(t) for t in sorted(gap)) + \
            (f" (lab bootstrap {host.name})" if any(toolchain.is_toolchain_tool(t) for t in gap) else "")
    if task.mem_gb > host.max_mem_gb:
        return f"mem_gb {task.mem_gb:g} > its {host.max_mem_gb:g}"
    if task.threads > host.thread_limit(task):
        return f"threads {task.threads:g} > its {host.thread_limit(task)}"
    if task.gpu:
        if not host.gpu_names:
            return "no card"
        if not any_card(task):
            return f"names the {gpu_lane(task.gpu)} card"
        if not card_lanes(task, host):
            vram = task.vram_gb or DEFAULT_VRAM_GB
            return f"vram_gb {vram:g} + {RESERVE_GB} reserve > its card"
    return "no room in one L3 group" if task.l3 else "does not fit"


def judged(task, spec):
    """Is the task's confinement judged at all? Not a timing job's (`timing`, `same_host`: its numbers
    must come from one machine), a tree job's home step (the desktop by design) or a task that opts in
    to EC2 by name (paid and elastic, approved per launch: not one machine)."""
    return not (in_timing_job(task, spec) or spec.get("same_host") or task.meta.get("same_host")
                or task.meta.get("home_for") or "ec2" in (task.hosts or ()))


def confined(spec, tasks, hosts, assume=False):
    """[(task, able host names, note)] for the judged tasks that can run on one owned host only (or
    none), when there is more than one owned host. `assume`: every ssh host has the tools (so only the
    spec confines), else only hosts never probed (the host table as labd last saw it)."""
    pool = owned(hosts)
    if len(pool) < 2:
        return []
    found = []
    for task in tasks:
        if not judged(task, spec):
            continue
        free = replace(task, meta=dict(task.meta))
        able = [h.name for h in pool if fits(free, h, assume)]
        if len(able) > 1:
            continue
        others = "; ".join(f"{h.name}: {why_not(free, h, assume)}" for h in pool if h.name not in able)
        where = f"only on {able[0]}" if able else "on no host"
        found.append((task, able, f"{task.name} can run {where} ({others})"))
    return found


def confinement(spec, tasks, hosts, assume=False):
    """Notes for tasks that can run on one owned host only (or none): "TASK can run only on HOST
    (other: reason; ...)". Empty when every task has at least two hosts (or there is one host)."""
    return [note for _, _, note in confined(spec, tasks, hosts, assume)]


def fixes(tasks, hosts):
    """The spec changes that would let these confined tasks run on more than one host, deduplicated."""
    pool = owned(hosts)
    out = []
    for task in tasks:
        if task.local_only:
            out.append("drop local_only: list the inputs outside the tree in `files` and read them as "
                       "\"$LAB_FILES/NAME\", or make it a tree job (scripts/lab/templates/job.toml)")
        if task.meta.get("local_inputs"):
            stray = (task.meta.get("portable") or {}).get("stray") or []
            out.append("stage the local paths it names through `files` (read \"$LAB_FILES/NAME\", write under "
                       "\"$LAB_OUT\") or make it a tree job with `tree` instead of a literal cwd"
                       + (f": {', '.join(stray[:4])}" if stray else ""))
        if task.hidden:
            out.append("a hidden window runs on the desktop only: if that is the point, say so with "
                       "confine = \"allow\" and why")
        if task.hosts:
            out.append("drop `hosts`: labd places by needs")
        if task.gpu and not any_card(task):
            out.append("ask for any card: gpu = true with vram_gb = its measured peak")
        others = sorted((h for h in pool if h.max_mem_gb < task.mem_gb), key=lambda h: -h.max_mem_gb)
        if others and sum(h.max_mem_gb >= task.mem_gb for h in pool) <= 1:
            top = others[0]
            out.append(f"lower mem_gb to {top.max_mem_gb:g} or less (the measured peak plus headroom) to reach "
                       + ", ".join(h.name for h in others if h.max_mem_gb >= top.max_mem_gb))
        narrow = sorted((h for h in pool if h.thread_limit(task) < task.threads), key=lambda h: -h.thread_limit(task))
        if narrow and sum(h.thread_limit(task) >= task.threads for h in pool) <= 1:
            out.append(f"lower threads to {narrow[0].thread_limit(task)} or less to reach {narrow[0].name}")
        if task.gpu and any_card(task) and task.vram_gb:
            out.append("lower vram_gb if the card's peak allows (vram_gb + 3 GB must fit the card)")
    return list(dict.fromkeys(out))


def l3_largest(host, headroom):
    """The largest l3 task (threads per instance) that `host` starts with some outside load on it: its
    largest group's share of usable threads, less `headroom` where labd counts outside load. None when
    its groups are unknown (not probed yet)."""
    if not host.groups:
        return None
    cap = max(host.group_cap(g) for g in range(len(host.groups)))
    return cap - (headroom if host.external_load else 0)


def sizing_refusals(spec, tasks, hosts, cfg):
    """Refusals for asks labd accepts but can never (or almost never) start: an l3 task wider than any
    group of its hosts leaves for outside load, and a quick task beyond the quick lane. `cfg`: [lab]."""
    out = []
    headroom = int(cfg.get("l3_headroom_threads", L3_HEADROOM))
    candidates = [h for h in hosts if h.enabled]   # EC2 only where the task names it (hosts.allowed)
    for task in tasks:
        if not task.l3:
            continue
        able = [h for h in candidates if fits(task, h, assume=True)]
        sizes = [l3_largest(h, headroom) for h in able]
        if not able or any(s is None for s in sizes):
            continue   # no host at all (the confinement note says so) or a host whose groups are unknown
        per = task.threads // task.instances
        best = max(sizes)
        if per > best:
            where = ", ".join(f"{h.name} {s}" for h, s in zip(able, sizes))
            size = f"threads = {best * task.instances}" if task.instances > 1 else f"threads = {best}"
            out.append((task.name, f"l3 = true with {per} threads{' per instance' if task.instances > 1 else ''} "
                        f"starts only on an L3 group with no other load at all ({where} is the largest that leaves "
                        f"{headroom} for outside load); ask {size} or less"))
    if spec.get("quick") or any(t.quick for t in tasks):
        limit_h = float(cfg.get("quick_max_est_h", float(cfg.get("quick_timeout_min", 15)) / 60))
        pools = [h.pool("quick") for h in hosts if h.enabled and h.kind != "ec2"]
        width = int(cfg.get("quick_max_threads", max(pools, default=0)))
        for task in tasks:
            if task.est_h is not None and task.est_h > limit_h:
                out.append((task.name, f"a quick task is for calls under {limit_h * 60:g} min (the quick lane "
                            f"kills it then), and est_h is {task.est_h:g}: submit it as an ordinary job (drop quick)"))
            if width and task.threads > width:
                out.append((task.name, f"a quick task may ask at most the quick pool's {width} threads, not "
                            f"{task.threads}: ask fewer, or submit it as an ordinary job (drop quick)"))
    names = {}
    for name, text in out:   # one line per cause, naming every task it holds for (a run and its timing)
        names.setdefault(text, []).append(name)
    return [f"{', '.join(dict.fromkeys(who))}: {text}" for text, who in names.items()]


# ---- the placement answer


def clock(at, now):
    """HH:MM, with the date when it is not today."""
    local, today = time.localtime(at), time.localtime(now)
    return time.strftime("%H:%M" if local[:3] == today[:3] else "%m-%d %H:%M", local)


def where_now(task, host, usage):
    """The card lane (or None for a CPU task) on which the task fits `host` now, or False."""
    for lane in card_lanes(task, host):
        if fits_now(on_lane(task, lane), host, usage) is not None:
            return lane
    return False


def behind(task, host, usage, running):
    """When the task would fit `host` as its running tasks end, soonest first: (end epoch, job) of the
    last one that must end; (None, job) when that one has no known end; None when it never fits with
    them all gone (outside load, or a reservation labd keeps)."""
    ends = sorted((r for r in running if r["host"] == host.name), key=lambda r: (r["end"] is None, r["end"] or 0))
    usage = usage.copy()
    for row in ends:
        if row.get("paused"):   # its threads were never charged: put them back so remove frees memory only
            usage.add(row["task"], row["group"], mem=False)
        usage.remove(row["task"], row["group"])
        if where_now(task, host, usage) is not False:
            return row["end"], row["job"]
    return None


def placement(spec, tasks, hosts, running, now):
    """One line per task group: where and when it starts. `hosts`: as labd last saw them (live_hosts,
    with external_threads set); `running`: dicts {job, task, host, group, end} of labd's running tasks
    (end: epoch seconds or None)."""
    usage = {h.name: Usage() for h in hosts}
    for row in running:
        if row["host"] in usage:
            usage[row["host"]].add(row["task"], row["group"])
            if row.get("paused"):   # a paused task's threads are free; its memory and card stay held
                usage[row["host"]].release(row["task"], row["group"])
    names = {t.name for t in tasks}
    groups = {}
    for task in tasks:
        deps = [d for d in task.deps if d in names]
        key = ("after", tuple(deps)) if deps else (
            "root", task.threads, task.mem_gb, str(task.gpu), task.vram_gb, task.l3, task.instances,
            tuple(task.hosts or ()), local_need(task), tuple(sorted(task_tools(task))), task.quick)
        groups.setdefault(key, []).append(task)
    lines = []
    for key, members in groups.items():
        task = members[0]
        label = task.name if len(members) == 1 else f"{task.name} and {len(members) - 1} more like it"
        if key[0] == "after":
            same = " on the same host" if not judged(task, spec) else ""
            lines.append(f"{label}: starts after {', '.join(key[1])}{same}")
            continue
        lines.append(f"{label}: {answer(task, hosts, usage, running, now)}")
    return lines


def answer(task, hosts, usage, running, now):
    able = [h for h in hosts if h.enabled and fits(task, h)]
    if not able:
        return "no host can run it (start time unknown)"
    up = [h for h in able if h.up]
    down = [h.name for h in able if not h.up]
    if not up:
        return f"waits: every host that can run it is down ({', '.join(down)}); start time unknown"

    def free(h):
        return h.usable - usage[h.name].threads - (h.external_threads if h.external_load else 0)

    order = cpu_host_order(task, up, free, usage)
    for host in order:
        lane = where_now(task, host, usage[host.name])
        if lane is not False:
            card = f" (the {lane} card)" if lane else ""
            return f"starts now on {host.name}{card}"
    waits = {h.name: behind(task, h, usage[h.name], running) for h in order}
    known = [(end, name, job) for name, wait in waits.items() if wait and wait[0] is not None
             for end, job in [wait]]
    note = f" (down: {', '.join(down)})" if down else ""
    if len(order) == 1:
        host = order[0].name
        wait = waits[host]
        if wait is None:
            return f"waits on {host}; start time unknown: it does not fit even with labd's work there gone " \
                   f"(outside load or a reservation){note}"
        end, job = wait
        if end is None:
            return f"waits on {host} behind {job}; start time unknown: {job} has no estimate{note}"
        return f"waits on {host} behind {job}, about {clock(max(end, now), now)}{note}"
    listed = ", ".join(h.name for h in order)
    if not known:
        unknown = [f"{name} behind {wait[1]} (no estimate)" if wait else f"{name} (outside load)"
                   for name, wait in waits.items()]
        return f"can run on: {listed}; all busy, start time unknown: {'; '.join(unknown)}{note}"
    end, name, job = min(known)
    return f"can run on: {listed}; all busy, earliest about {clock(max(end, now), now)} ({name} behind {job}){note}"


def end_of(started, est_h, now, grace_h):
    """A running task's expected end from its estimate: started + est_h, or now + grace once past it."""
    if not est_h or started is None:
        return None
    end = started + est_h * 3600
    return end if end > now else now + grace_h * 3600


# ---- card checks (LAB-OVERRUN)

def whole_suites(argv):
    """The whole-workspace test runs in an argv (its `-c` code and a cargo-test's command included, as
    text): each `cargo test` / `cargo nextest run` with --workspace or --all, or with no -p, that runs
    tests (not --no-run), as the words that make it up."""
    found = []
    for words in segments(strip_comments(" ".join(str(a) for a in argv or ()))):
        if Path(words[0]).name != "cargo":
            continue
        rest = words[1:]
        while rest and rest[0].startswith(("-", "+")):
            rest = rest[1:]
        if not rest:
            continue
        sub, args = rest[0], rest[1:]
        if sub == "nextest":
            if not args or args[0] not in ("run", "r"):
                continue
            args = args[1:]
        elif sub not in ("test", "t"):
            continue
        if "--" in args:
            args = args[:args.index("--")]
        if "--no-run" in args:
            continue
        packages = [a for a in args if a in ("-p", "--package") or a.startswith("--package=")
                    or (a.startswith("-p") and len(a) > 2 and not a.startswith("--"))]
        if "--workspace" in args or "--all" in args or not packages:
            found.append(" ".join(["cargo", *rest[:2 if sub == "nextest" else 1], *args])[:120])
    return found


def card_check_refusals(spec, tasks, cfg):
    """Refusals for a check that would hold a card for hours (the module notes, Card checks)."""
    kind = spec.get("kind")
    if kind not in ("cargo-test", "command"):
        return []
    out = []
    runs = [(task.name, task.gpu, task.argv) for task in tasks]
    runs += [(kind, spec.get("gpu"), spec.get(key)) for key in ("command", "argv") if isinstance(spec.get(key), list)]
    whole = {}
    for name, gpu, argv in runs:
        if gpu:
            for suite in whole_suites(argv):
                whole.setdefault(suite, name)
    for suite, name in whole.items():
        out.append(f"{name}: `{suite}` runs a whole workspace test suite while asking for a card (gpu), so the "
                   "card is held for the whole suite. Fix: run the device tests as their own job limited with -p "
                   "and --lib --tests (e.g. `cargo nextest run -p cubarium-gpu --lib --tests`, gpu = true) and the "
                   "rest with no card (`--workspace --exclude cubarium-gpu`, gpu = false); "
                   "scripts/merge-checks/submit.py already splits them")
    allowed_one = spec.get("confine") == "allow" and str(spec.get("why") or "").strip()
    timing = "timing" in spec or any(in_timing_job(task, spec) for task in tasks)
    if kind == "cargo-test" and spec.get("gpu") and not allowed_one and not timing:
        limit = float(cfg.get("gpu_check_max_h", GPU_CHECK_MAX_H))
        asks = [t.est_h for t in tasks if t.gpu and isinstance(t.est_h, (int, float))]
        if isinstance(spec.get("est_h"), (int, float)) and not isinstance(spec.get("est_h"), bool):
            asks.append(spec["est_h"])
        est = max(asks, default=None)
        if est is not None and est > limit:
            out.append(f"a cargo-test asking for a card with est_h = {est:g} holds that card for hours "
                       f"([lab] gpu_check_max_h = {limit:g}): never hold cards for hours with a check. Fix: run "
                       "only the device tests on the card, limited with -p and --lib --tests (scripts/merge-checks/"
                       "submit.py), and the rest with no card; if it truly needs the card that long: "
                       "confine = \"allow\" and why = \"<reason>\"")
    return out
