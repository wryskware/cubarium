"""Read-only, approximate schedules for the dashboard, using labd's placement rules.

This is a projection of already planned tasks, not another scheduler. Unknown
running durations keep their allocations; unknown pending work is not invented.
Transfers, live VRAM admission, preemption and future stages remain outside it.
"""

from collections import Counter
from dataclasses import dataclass, field
import math

from .core import gpu_lane
from .hosts import Usage, could_ever_fit, cpu_host_order, decode_group, fits


def hours_label(hours):
    if hours is None or not math.isfinite(hours):
        return '?'
    return f'{hours:.1f}h' if hours >= 1 else f'{math.ceil(max(0, hours) * 60)}m'


def meter(value, capacity, width=18):
    fraction = min(1, max(0, value / capacity)) if capacity > 0 else 0
    filled = round(fraction * width)
    return '[' + '█' * filled + '·' * (width - filled) + ']'


@dataclass
class Work:
    key: tuple
    task: object
    state: str
    hours: float | None
    host: str | None = None
    group: object = None
    priority: int = 0
    submitted: float = 0
    seq: int = 0
    problem: str = ''
    suspended: bool = False


@dataclass
class Span:
    work: Work
    host: str
    group: object
    start: float
    end: float


@dataclass
class Outlook:
    hosts: dict
    spans: list = field(default_factory=list)
    issues: Counter = field(default_factory=Counter)
    queued_h: float = 0
    queued_known: int = 0
    queued_unknown: int = 0
    floor_h: float = 0
    initial: dict = field(default_factory=dict)

    @property
    def finish_h(self):
        return max((s.end for s in self.spans if math.isfinite(s.end)), default=0)

    @property
    def horizon_h(self):
        # A shared time axis across every host/device, with a readable endpoint.
        finish = max(1, self.finish_h)
        return next((h for h in (1, 3, 6, 12, 24, 48, 72, 168) if h >= finish), math.ceil(finish / 24) * 24)

    def trace(self, host, device=None, width=24):
        """Time-weighted allocations per bucket, rather than endpoint sampling."""
        machine = self.hosts[host]
        capacity = 1 if device else machine.usable
        step = self.horizon_h / width
        values = []
        for i in range(width):
            start, end = i * step, (i + 1) * step
            area = 0
            for span in self.spans:
                if span.host != host:
                    continue
                task = span.work.task
                if device and gpu_lane(task.gpu) != device:
                    continue
                if not device and span.work.suspended:
                    continue
                charge = (1 / machine.gpu_share_max if task.gpu_share else 1) if device else task.threads
                area += max(0, min(end, span.end) - max(start, span.start)) * charge
            values.append(area / (step * capacity) if capacity else 0)
        return ''.join('·' if v <= 0 else '▁▂▃▄▅▆▇█'[min(7, max(0, math.ceil(v * 8) - 1))] for v in values)

    def summary(self):
        if self.issues:
            headline = (f'Finish unknown · known plan ~{hours_label(self.finish_h)}'
                        if any(math.isfinite(s.end) for s in self.spans) else 'Finish unknown')
        else:
            headline = f'Planned work clears ~{hours_label(self.finish_h)}'
        issues = ', '.join(f'{count} {name}' for name, count in self.issues.items() if count)
        minimum = (f'~{hours_label(self.floor_h)} at full capacity' if self.floor_h or not (self.queued_known + self.queued_unknown)
                   else '? (work or capacity unknown)')
        unknown = ' + ?' if self.queued_unknown else ''
        lines = [headline, f'Queued CPU minimum {minimum}',
                 f'{self.queued_h:.3g} known queued thread-h{unknown} · {sum(h.usable for h in self.hosts.values() if h.up)} usable threads']
        if issues:
            lines.append(issues)
        lines.append(f'Load forecast: now → +{hours_label(self.horizon_h)} · low ▁ to high █')
        return lines

    def cpu_lines(self):
        lines = []
        for name, host in self.hosts.items():
            used = self.initial.get(name, 0)
            memory = sum(s.work.task.mem_gb for s in self.spans if s.host == name and s.work.state == 'running')
            lines += [f'{name} {used:g}/{host.usable} allocated · {host.cpus} logical'
                      + ('' if host.up else ' · DOWN'),
                      f'{meter(used, host.usable)} now · RAM {memory:g}/{host.max_mem_gb:g}G',
                      f'{self.trace(name)} +{hours_label(self.horizon_h)}']
        return lines


def project(work, hosts, completed=(), holds=()):
    """Greedy priority/FIFO projection. Running work keeps its current placement."""
    result = Outlook(hosts)
    done = set(completed)
    locations = {key: host for key, host in completed.items()} if isinstance(completed, dict) else {}
    pending, active = [], []
    known_queue = []
    by_key = {item.key: item for item in work}
    for item in work:
        if item.state == 'pending' and item.hours is None:
            result.queued_unknown += 1
        if item.state == 'pending' and item.hours is not None:
            result.queued_known += 1
            result.queued_h += item.task.threads * item.hours
            eligible = frozenset(name for name, h in hosts.items() if h.up and could_ever_fit(item.task, h))
            if eligible:
                known_queue.append((item, eligible))
                result.floor_h = max(result.floor_h, item.hours / max(hosts[n].speed for n in eligible))
        if item.problem or item.hours is None:
            result.issues[item.problem or 'unestimated'] += 1
        if item.state == 'running':
            if item.host not in hosts:
                result.issues['host unavailable'] += 1
                continue
            end = math.inf if item.problem or item.hours is None else item.hours
            span = Span(item, item.host, decode_group(item.group), 0, end)
            active.append(span)
            result.spans.append(span)
            locations[item.key] = item.host
        elif not item.problem and item.hours is not None:
            pending.append(item)
    # Host-affinity cuts give a useful capacity floor even when a full ETA is unknown.
    pools = {eligible for _, eligible in known_queue}
    pools.add(frozenset(name for name, h in hosts.items() if h.up))
    for pool in pools:
        capacity = sum(hosts[n].usable * hosts[n].speed for n in pool)
        demand = sum(w.task.threads * w.hours for w, eligible in known_queue if eligible <= pool)
        if capacity:
            result.floor_h = max(result.floor_h, demand / capacity)
    result.initial = {name: sum(s.work.task.threads for s in active if s.host == name and not s.work.suspended)
                      for name in hosts}
    pending.sort(key=lambda w: (-w.priority, w.submitted, w.seq, w.key))
    now = 0
    while pending or active:
        ending = [s for s in active if s.end <= now]
        done.update(s.work.key for s in ending)
        active = [s for s in active if s.end > now]
        usage = {name: Usage() for name in hosts}
        for span in active:
            usage[span.host].add(span.work.task, span.group)
            if span.work.suspended:
                usage[span.host].release(span.work.task, span.group)
        for item in pending[:]:
            task = item.task
            if any((item.key[0], dep) not in done for dep in task.deps):
                continue
            prior = task.meta.get('timing_for') or task.meta.get('prebuild')
            pinned = locations.get((item.key[0], prior)) if prior else None
            candidates = cpu_host_order(task, sorted(hosts.values(), key=lambda h: h.name),
                                        lambda h: h.usable - usage[h.name].threads, usage)
            for host in candidates:
                if prior and host.name != pinned:
                    continue
                target = by_key.get((item.key[0], task.meta.get('prebuild_for')))
                if target and not could_ever_fit(target.task, host):
                    continue
                if (host.name, gpu_lane(task.gpu)) in holds:
                    continue
                group = fits(task, host, usage[host.name])
                if group is None:
                    continue
                span = Span(item, host.name, group, now, now + item.hours / host.speed)
                active.append(span)
                result.spans.append(span)
                locations[item.key] = host.name
                usage[host.name].add(task, group)
                pending.remove(item)
                break
        ends = [s.end for s in active if math.isfinite(s.end) and s.end > now]
        if not ends:
            break
        now = min(ends)
    result.issues['blocked'] += len(pending)
    result.issues += Counter()  # drop zero counts
    return result
