"""Read-only dashboard data and progress estimates; interactive UI lives in tui."""

from dataclasses import dataclass, replace
import json
import math
import os
from pathlib import Path
import shutil
import sys
import textwrap
import time

from . import learn
from .core import Task, gpu_lane
from .gpuguard import HOLD_KEY, WATCH_KEY
from .hosts import Host, Inventory, group_label, lane, local_groups
from .outlook import Work, hours_label, project
from .preempt import frozen_info, frozen_seconds, operator_end, paused_info
from .store import Store, TERMINAL
from .stops import rule_labels


def number(value):
    try:
        result = float(str(value).rstrip('x'))
        return result if math.isfinite(result) else None
    except (ValueError, TypeError):
        return None


def read_json(path):
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError):
        return {}


def duration(seconds):
    if seconds is None:
        return '?'
    minutes = max(0, math.ceil(seconds / 60))
    return f'{minutes // 60}h{minutes % 60:02}m' if minutes >= 60 else f'{minutes}m'


def gpu_label(spec):
    device = gpu_lane(spec.get('gpu'))
    if not device:
        return ''
    label = f"GPU {device} {'shared' if spec.get('gpu_share') else 'exclusive'}"
    if spec.get('vram_gb') is not None:
        label += f" · VRAM budget {spec['vram_gb']:g} GiB"
    if spec.get('meta', {}).get('timing_for'):
        label += f" · timing phase; {spec['timeout_h'] * 60:g} min cap"
    return label


def queued_workload(jobs, tasks, width=80):
    """Requested capacity × estimated wall time, for planned pending work only.

    GPU task-hours overlap under sharing and include the same tasks' CPU costs.
    Neither measure is a queue-drain ETA or measured utilization.
    """
    active = {j['id'] for j in jobs if j['state'] not in TERMINAL}
    planned = {t['job'] for t in tasks}
    pending = [json.loads(t['spec']) for t in tasks
               if t['job'] in active and t['state'] == 'pending']
    cpu, gpu = [], {}
    for spec in pending:
        hours = number(spec.get('est_h'))
        hours = hours if hours is not None and hours > 0 else None
        cpu.append(hours * spec.get('threads', 1) if hours is not None else None)
        device = gpu_lane(spec.get('gpu'))
        if device:
            gpu.setdefault(device, []).append(hours)

    def total(values):
        known = [v for v in values if v is not None]
        unknown = len(values) - len(known)
        if not known and unknown:
            return f'? ({unknown} unestimated)'
        label = f'~{sum(known):.3g}' if known else '0'
        return label + (f' + {unknown} unestimated' if unknown else '')

    lines = [f'QUEUED CPU thread-h: {total(cpu)} · {len(pending)} tasks',
             'GPU task-h: ' + (' · '.join(f'{d} {total(v)}' for d, v in sorted(gpu.items())) or '0.0')]
    unplanned = len(active - planned)
    if unplanned:
        lines.append(f'+ {unplanned} jobs not yet planned (work unknown)')
    return [part for line in lines for part in textwrap.wrap(line, max(1, width),
                                                            break_long_words=False, break_on_hyphens=False)]


@dataclass
class Progress:
    done: float | None = 0
    total: float | None = None
    rate: float | None = None       # work units per second
    estimate: bool = False
    set_left: float | None = None   # seconds left that `lab estimate` gave a running task

    @property
    def fraction(self):
        return min(1, max(0, self.done / self.total)) if self.total and self.done is not None else None

    @property
    def eta(self):
        if self.set_left is not None:
            return max(0, self.set_left)
        if self.total is None or self.done is None:
            return None
        remaining = max(0, self.total - self.done)
        return 0 if remaining == 0 else remaining / self.rate if self.rate else None

    def label(self):
        fraction = self.fraction
        bar = '?' if fraction is None else '█' * int(fraction * 8) + '░' * (8 - int(fraction * 8))
        percent = '?' if fraction is None else f'{fraction * 100:.0f}%'
        mark = '~' if self.estimate else ''
        if self.set_left is not None:
            when = f'~{duration(self.set_left)} (set)' if self.set_left > 0 else f'overdue {duration(-self.set_left)} (set)'
            return f'[{bar}] {mark}{percent} ETA {when}'
        return f'[{bar}] {mark}{percent} ETA {mark}{duration(self.eta)}'


class Dashboard:
    def __init__(self, paths):
        self.paths = paths
        self.store = Store(paths, readonly=True)
        self.inventory = Inventory.load(paths.hosts)   # no topology subprocess or remote probes
        # Learned eta and bound (labkit/learn.py), rebuilt when executions close.
        self.learner = learn.Learner(self.store, self.inventory.get, clock=time.time)
        self.learn_jobs = {}
        self.samples = {}
        self.cpu_sample = None
        self.local_topology = None
        if any(h.kind == 'local' and self.inventory.data['hosts'][h.name].get('groups') in ('auto', 'live')
               for h in self.inventory.hosts.values()):
            try:
                self.local_topology = local_groups(paths.repo / 'scripts/run-study.py')
            except (OSError, RuntimeError, ValueError):
                pass

    def close(self):
        self.store.db.close()

    def cpu(self):
        try:
            values = list(map(int, Path('/proc/stat').read_text().splitlines()[0].split()[1:9]))
            sample = sum(values), values[3] + values[4]
        except (OSError, ValueError, IndexError):
            return None
        previous, self.cpu_sample = self.cpu_sample, sample
        if previous is None or sample[0] <= previous[0]:
            return None
        return max(0, min(100, 100 * (1 - (sample[1] - previous[1]) / (sample[0] - previous[0]))))

    def sim(self, root, start, total, state, now):
        """Absolute status minutes become work since this stage's checkpoint."""
        try:
            fields = dict(token.split('=', 1) for token in (root / 'run/status').read_text().split() if '=' in token)
        except OSError:
            fields = {}
        minute, end, speed = (number(fields.get(key)) for key in ('minute', 'end', 'speed'))
        if start is None:   # a fork: the stage starts `total` before the end its status names
            start = end - total if end is not None and total is not None else minute or 0
        if total is None and end is not None:
            total = max(0, end - start)
        if minute is None and state not in ('done', 'pending', 'queued'):
            return Progress(None, total)
        done = max(0, minute - start) if minute is not None else 0
        if state == 'done' and total is not None:
            done = total
        rate = speed / 60 if speed is not None and speed > 0 else None
        key = str(root)
        previous = self.samples.get(key)
        if minute is not None:
            if previous and minute > previous[1] and now > previous[0]:
                rate = (minute - previous[1]) / (now - previous[0])
                self.samples[key] = (now, minute, rate)
            elif previous and minute == previous[1]:
                rate = previous[2] or rate
            else:
                self.samples[key] = (now, minute, rate)
        return Progress(min(done, total) if total else done, total, rate)

    def batch(self, root, state, now):
        manifest = read_json(root / 'batch/batch.json')
        runs = manifest.get('runs', [])
        hours = number(manifest.get('args', {}).get('hours'))
        if not runs or not hours:
            return Progress()
        pieces = []
        for run in runs:
            start = number(manifest.get('load_minutes', {}).get(str(run['seed']), 0)) or 0
            child = root / 'batch' / run['arm'] / f"s{run['seed']}"
            # batch.json is written at stage boundaries; DONE is the current child's truth.
            child_state = 'done' if (child / 'run/DONE').exists() else 'pending'
            pieces.append(self.sim(child, start, hours * 60, child_state, now))
        total = sum(p.total for p in pieces)
        done = total if state == 'done' else sum(p.done for p in pieces)
        parallel = manifest.get('max_parallel', 1)
        rates = [p.rate for p in pieces if p.rate and p.fraction != 1]
        rate = sum(rates[:parallel]) if rates else None
        etas = [p.eta for p in pieces if p.rate and p.fraction != 1]
        if rate and etas:
            # Aggregate throughput cannot finish before the slowest active run.
            eta = max((total - done) / rate, max(etas))
            rate = (total - done) / eta if eta else rate
        return Progress(done, total, rate)

    def learned(self, row, task=None):
        """The learned Estimate for a task row: on its host when running, any host when pending."""
        task = task or Task.from_dict(dict(json.loads(row['spec']), name=row['name']))
        view = dict(row)
        if view['state'] != 'running':
            view['host'] = None
        return learn.for_task_row(self.learner, self.store, view, task, self.learn_jobs)

    def task(self, job, row, now):
        """A task's Progress; a running task's `lab estimate` replaces its ETA (marked set)."""
        progress = self.measured(job, row, now)
        set_end = operator_end(row, now) if row['state'] == 'running' and row['started'] is not None else None
        if set_end is not None:
            progress.set_left = set_end - now
        return progress

    def measured(self, job, row, now):
        spec = json.loads(row['spec'])
        root = Path(spec.get('outputs') or Path(job['out']) / row['name'])
        if job['kind'] == 'batch':
            result = self.batch(root, row['state'], now)
            if result.total is not None:
                return result
        if job['kind'] == 'ab':
            job_spec = json.loads(job['spec'])
            stage = spec.get('meta', {}).get('stage')
            # ab.py's horizons(): a fork from a library save always runs the early stage.
            early = (job_spec.get('early_read', True) and bool(job_spec.get('expect_metric'))
                     or job_spec.get('start_library') is not None)
            start = job_spec.get('early_minute', 20) if stage == 'continuation' else 0
            total = (job_spec.get('early_minute', 20) if stage == 'early' and early
                     else job_spec['hours'] * 60 - start)
            # A fork's status counts minutes from its save's minute (243, 723, ...), not 0:
            # its stage starts at its end minus the stage's length.
            if job_spec.get('start_library') is not None:
                start = None
            return self.sim(root, start, total, row['state'], now)
        est = number(spec.get('est_h'))
        learned = self.learned(row)
        if learned.usable and not learned.from_now:
            est = learned.eta_h    # a learned whole-run eta replaces est_h here (still marked ~)
        if est and est > 0:
            total = est * 3600
            elapsed = max(0, now - row['started']) if row['started'] is not None else 0
            done = total if row['state'] == 'done' else min(total * .99, elapsed)
            return Progress(done, total, 1, True)
        return Progress()

    def job(self, job, tasks, now):
        pieces = [self.task(job, row, now) for row in tasks]
        if job['kind'] == 'ab':
            spec = json.loads(job['spec'])
            if spec.get('preflight_only'):
                return Progress()
            total = len(spec['seed_list']) * len(spec['arms']) * spec['hours'] * 60
        elif pieces and all(p.total is not None for p in pieces):
            total = sum(p.total for p in pieces)
        else:
            return Progress()
        if any(p.done is None for p in pieces):
            return Progress(None, total)
        done = sum(p.done for p in pieces)
        rates = [p.rate for p, row in zip(pieces, tasks) if row['state'] == 'running' and p.rate]
        # Throughput ETA includes queued work and not-yet-spawned continuation stages.
        active = [p for p, row in zip(pieces, tasks) if row['state'] == 'running']
        rate = sum(rates) if rates and all(p.rate for p in active) else None
        if rate:
            eta = max((total - done) / rate, max((p.eta or 0 for p in active), default=0))
            rate = (total - done) / eta if eta else rate
        if job['state'] == 'done':
            done = total
        return Progress(done, total, rate, any(p.estimate for p in pieces))

    def hosts(self, tasks, cpu):
        lines = ['HOSTS (mem = labd allocated/cap GB; remote load is cached)']
        hosts = dict(self.inventory.hosts)
        ec2 = self.store.kv_get('ec2', {})
        if ec2.get('state') == 'up':
            info = self.inventory.instance_type(ec2.get('type'))
            cfg = self.inventory.ec2
            hosts['ec2'] = Host(name='ec2', kind='ec2', cpus=info.get('cpus', 64),
                                max_mem_gb=cfg.get('max_mem_gb', 64),
                                max_cpu_fraction=cfg.get('max_cpu_fraction', .9),
                                reserve_cpus=cfg.get('reserve_cpus', 1))
        for name, host in hosts.items():
            probe = self.store.kv_get(f'host:{name}', {})
            mine = [t for t in tasks if t['state'] == 'running' and t['host'] == name]
            running = [json.loads(t['spec']) for t in mine if not frozen_info(t)]  # frozen/paused: memory only
            used = sum(t.get('threads', 1) for t in running)
            build, quick = (sum(t.get('threads', 1) for t in running if lane(t) == which)
                            for which in ('build', 'quick'))
            mem = sum(json.loads(t['spec']).get('mem_gb', 1) for t in mine)
            load = os.getloadavg()[0] if host.kind == 'local' else probe.get('load')
            up = host.kind == 'local' or probe.get('up') or (name == 'ec2' and ec2.get('state') == 'up')
            load_label = f'{load:.1f}' if isinstance(load, (int, float)) else '?'
            if probe.get('nproc'):
                host.cpus = probe['nproc']
            if host.kind == 'local':
                fraction = cpu / 100 if cpu is not None else None
                meter = Progress(fraction or 0, 1 if fraction is not None else None).label().split(' ETA')[0]
                metric = f'CPU {meter}'
            else:
                metric = f"load {load_label}/{host.cpus} cpus"
            lines.append(f"{name} {'up' if up else 'down'} {metric} thr {host.thread_label(used, build, quick)} mem {mem:g}/{host.max_mem_gb:g} load {load_label}")
        return lines

    def outlook(self, jobs, tasks, now):
        hosts = {}
        for name, original in self.inventory.hosts.items():
            probe = self.store.kv_get(f'host:{name}', {})
            hosts[name] = replace(original,
                up=bool(original.enabled and (original.kind == 'local' or probe.get('up'))),
                cpus=probe.get('nproc') or original.cpus,
                groups=(self.local_topology if original.kind == 'local' else probe.get('groups')) or original.groups)
        ec2 = self.store.kv_get('ec2', {})
        if ec2.get('state') == 'up':
            info, cfg = self.inventory.instance_type(ec2.get('type')), self.inventory.ec2
            probe = self.store.kv_get('host:ec2', {})
            hosts['ec2'] = Host(name='ec2', kind='ec2', arch=info.get('arch', 'aarch64'),
                cpus=probe.get('nproc') or info.get('cpus', 64), groups=probe.get('groups'),
                max_mem_gb=cfg.get('max_mem_gb', info.get('mem_gb', 64) - cfg.get('reserve_mem_gb', 4)),
                max_cpu_fraction=cfg.get('max_cpu_fraction', 1), reserve_cpus=cfg.get('reserve_cpus', 0),
                speed=info.get('speed', 1))
        active_jobs = {j['id']: dict(j) for j in jobs if j['state'] not in TERMINAL}
        work, completed = [], {}
        for raw in tasks:
            row = dict(raw)
            key = row['job'], row['name']
            if row['state'] == 'done':
                completed[key] = row['host']
            if row['job'] not in active_jobs or row['state'] not in ('pending', 'running'):
                continue
            job = active_jobs[row['job']]
            spec = json.loads(row['spec'])
            spec.setdefault('name', row['name'])
            task = Task.from_dict(spec)
            task.meta.setdefault('kind', job['kind'])
            js = json.loads(job['spec'])
            task.quick = bool(task.quick or js.get('quick'))
            hours = number(task.est_h)
            hours = hours if hours is not None and hours > 0 else None
            learned = self.learned(row, task)
            if learned.usable and row['state'] == 'pending':
                hours = learned.eta_h   # the learned eta (labkit/learn.py), not est_h
            problem, suspended = '', bool(frozen_info(row))
            if suspended or js.get('paused'):
                problem = 'paused/frozen'
            elif row['state'] == 'running':
                progress = self.task(job, row, now)
                elapsed_h = max(0, now - row['started'] - frozen_seconds(row, now)) / 3600 \
                    if row['started'] is not None else 0
                if progress.set_left is not None:
                    hours = progress.set_left / 3600   # `lab estimate`, ahead of measured and learned
                    if hours <= 0:
                        hours, problem = None, 'over estimate'
                elif not progress.estimate and progress.eta is not None and progress.eta > 0:
                    hours = progress.eta / 3600
                elif learned.usable and row['started'] is not None:
                    hours = learned.eta_h if learned.from_now else learned.eta_h - elapsed_h
                    if learned.overrun_h is not None and elapsed_h > learned.overrun_h:
                        hours, problem = None, 'overrun'
                    elif hours <= 0:
                        hours, problem = None, 'over estimate'
                elif hours is not None and row['started'] is not None:
                    speed = hosts[row['host']].speed if row['host'] in hosts else 1
                    hours = hours / speed - max(0, now - row['started'] - frozen_seconds(row, now)) / 3600
                    if hours <= 0:
                        hours, problem = None, 'over estimate'
                else:
                    hours = None
            if hours is None and not problem:
                problem = 'unestimated'
            work.append(Work(key, task, row['state'], hours, row['host'], row['grp'],
                             job['priority'] + task.priority, job['submitted'], row['seq'], problem, suspended))
        holds = self.store.kv_get(HOLD_KEY, {})
        closed = {(h.name, device) for h in hosts.values() for device in h.gpu_names
                  if (h.name if device == '5090' else f'{h.name}-{device}') in holds}
        result = project(work, hosts, completed, closed)
        unplanned = len(set(active_jobs) - {t['job'] for t in tasks})
        if unplanned:
            result.issues['unplanned jobs'] = unplanned
        spooled = sum(1 for _ in (self.paths.state / 'incoming').glob('*.json'))
        if spooled:
            result.issues['spooled jobs'] = spooled
        return result

    def gpus(self, tasks, outlook=None):
        """Read cached lane holds and allocations; never probe a device or remote host."""
        holds = self.store.kv_get(HOLD_KEY, {})
        running = [(t, json.loads(t['spec'])) for t in tasks if t['state'] == 'running']
        lines = []
        for host in self.inventory.hosts.values():
            for device in host.gpu_names:
                key = host.name if device == '5090' else f'{host.name}-{device}'
                hold = holds.get(key)
                mine = [(t, s) for t, s in running
                        if t['host'] == host.name and gpu_lane(s.get('gpu')) == device]
                shared = sum(bool(s.get('gpu_share')) for _, s in mine)
                budget = sum(s.get('vram_gb') or 0 for _, s in mine)
                status = 'HELD' if hold else ('shared ' + f'{shared}/{host.gpu_share_max}' if shared
                                               else 'exclusive' if mine else 'OPEN · idle')
                line = f'GPU {host.name}-{device} {status}'
                if mine:
                    line += f' · VRAM budget {budget:g} GiB' if all(s.get('vram_gb') for _, s in mine) else ' · VRAM budget ?'
                    suspended = sum(bool(frozen_info(t)) for t, _ in mine)
                    if suspended:
                        line += f' · {suspended} paused/frozen'
                lines.append(line)
                if outlook and host.name in outlook.hosts:
                    lines.append(f'  {outlook.trace(host.name, device)} +{hours_label(outlook.horizon_h)}')
                if hold:
                    lines.append(f"  Hold: {hold.get('source', '?')} · {hold.get('line', '?')}")
                watch_key = WATCH_KEY if host.kind == 'local' else f'{WATCH_KEY}:{host.name}'
                watch = self.store.kv_get(watch_key, {})
                if watch.get('state') != 'watching':
                    lines.append(f"  {host.name}-{device} fault watch: {watch.get('state', '?')}"
                                 + (f" · {watch['error']}" if watch.get('error') else ''))
        return lines

    def frame(self, width=80, now=None):
        now = time.time() if now is None else now
        cpu = self.cpu()
        self.learner.refresh()
        self.learn_jobs.clear()
        jobs = self.store.q('SELECT * FROM jobs ORDER BY submitted DESC')
        tasks = self.store.q('SELECT * FROM tasks ORDER BY seq, name')
        outlook = self.outlook(jobs, tasks, now)
        lines = ['lab top | q quit | arrows scroll | refresh 2s | ~ estimate',
                 *outlook.summary(), *queued_workload(jobs, tasks, width),
                 *outlook.cpu_lines(), *self.hosts(tasks, cpu), *self.gpus(tasks, outlook),
                 'JOBS id kind state run/pend/done/bad age progress ETA']
        for job in jobs:
            if job['state'] in TERMINAL:
                continue
            mine = [t for t in tasks if t['job'] == job['id']]
            counts = [sum(t['state'] == s for t in mine) for s in ('running', 'pending', 'done')]
            counts.append(sum(t['state'] not in ('running', 'pending', 'done', 'skipped') for t in mine))
            age = duration(now - (job['submitted'] or now))
            label = self.job(job, mine, now).label()
            details = f" {job['kind']} {job['state']} {'/'.join(map(str, counts))} {age}"
            room = max(5, width - len(details) - len(label) - 1)
            identifier = job['id']
            if len(identifier) > room:
                identifier = identifier[:room - 5] + '…' + identifier[-4:]
            lines.append(f'{identifier}{details} {label}')
            lines.extend(f'  {label}' for label in rule_labels(json.loads(job['spec'])))
            for row in mine:
                if row['state'] == 'running':
                    label = self.task(job, row, now).label()
                    location = f"{row['host']}:{group_label(row['grp'])}"
                    prefix = f"  {location} {row['name']}" + (" PAUSED" if paused_info(row) else
                                                               " FROZEN" if frozen_info(row) else "")
                    lines.append(f'{prefix[:max(10, width - len(label) - 1)]} {label}')
                spec = json.loads(row['spec'])
                if row['state'] in ('pending', 'running') and spec.get('gpu'):
                    lines.append(f"    {row['name']}: {gpu_label(spec)}")
                if spec.get('meta', {}).get('timing_for') and row['state'] in ('pending', 'running'):
                    lines.append(f"    timing phase {row['state']}; exclusive; {spec['timeout_h'] * 60:g} min cap"
                                 + (f"; {row['reason']}" if row['reason'] else ''))
        incoming = self.paths.state / 'incoming'
        for spec in sorted(incoming.glob('*.json')):
            lines.append(f'{spec.stem} spooled (waiting for labd) progress ? ETA ?')
        lines.append('RECENTLY FINISHED (DONE reason)')
        recent = sorted((j for j in jobs if j['state'] in TERMINAL), key=lambda j: j['finished'] or 0, reverse=True)[:3]
        for job in recent:
            try:
                reason = (Path(job['out']) / 'DONE').read_text().strip()
            except OSError:
                reason = job['reason'] or '?'
            lines.append(f"{job['id']} {job['state']} {reason}")
            lines.extend(f'  {label}' for label in rule_labels(json.loads(job['spec'])))
        # Keep control characters from subprocess reasons out of the terminal.
        return [''.join(c if c.isprintable() else ' ' for c in line)[:width] for line in lines]


def cmd_top(args, paths):
    dashboard = Dashboard(paths)
    try:
        if args.once or not (sys.stdin.isatty() and sys.stdout.isatty()):
            dashboard.cpu()
            time.sleep(.1)  # first frame needs two /proc/stat samples
            print('\n'.join(dashboard.frame(width=shutil.get_terminal_size((80, 24)).columns)))
            return
        import curses
        from .tui import TerminalUI
        try:
            curses.wrapper(TerminalUI(dashboard).run)
        except KeyboardInterrupt:
            pass
    finally:
        dashboard.close()
