"""Curses workspace for labd. Reads cached state; only confirmed cancel writes control."""

from collections import Counter, defaultdict
import curses
import json
import os
from pathlib import Path
import shlex
import sqlite3
import stat
import textwrap
import time
import unicodedata

from .hosts import group_label
from .preempt import frozen_info, paused_info
from .store import TERMINAL, spool
from .stops import rule_labels
from .top import Progress, duration, gpu_label, queued_workload


FILTERS = ('Active', 'All', 'Finished', 'Failed')
VIEWS = ('Tasks', 'Logs', 'Events')


def clean(value):
    """Untrusted output cannot inject terminal controls or bidi formatting."""
    return ''.join(c if c.isprintable() else ' ' for c in str(value))


def clip(value, width):
    """Clip to terminal cells, including wide characters, without splitting a glyph."""
    result, cells = [], 0
    for char in clean(value):
        size = 0 if unicodedata.combining(char) else 2 if unicodedata.east_asian_width(char) in ('W', 'F') else 1
        if cells + size > max(0, width):
            break
        result.append(char)
        cells += size
    return ''.join(result)


def tail(path, limit=65536):
    """Bound disk work even for multi-GB study logs; never block on a pipe."""
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
        with os.fdopen(fd, 'rb') as stream:
            info = os.fstat(stream.fileno())
            if not stat.S_ISREG(info.st_mode):
                return []
            start = max(0, info.st_size - limit)
            stream.seek(start)
            data = stream.read(limit)
            if start:
                data = data.partition(b'\n')[2]
        return data.decode('utf-8', errors='replace').splitlines()
    except OSError:
        return []


def tone(state):
    if state in ('failed', 'rejected', 'cancelled', 'canceled', 'lost'):
        return 'bad'
    if state in ('done', 'up'):
        return 'good'
    if state in ('running', 'building'):
        return 'accent'
    return 'warn'


class Workspace:
    """Selection survives refresh and filtering; presentation never mutates the database."""

    def __init__(self, dashboard):
        self.dashboard = dashboard
        self.jobs, self.tasks, self.hosts, self.incoming = [], {}, [], []
        self.gpus = []
        self.outlook = None
        self.progress = {}
        self.filter = 0
        self.query = ''
        self.selected = None
        self.task_index = 0
        self.view = 0
        self.offset = 0
        self.now = 0
        self.error = ''

    def refresh(self):
        try:
            store = self.dashboard.store
            jobs = [dict(j) for j in store.q('SELECT * FROM jobs ORDER BY submitted DESC, id')]
            tasks = [dict(t) for t in store.q('SELECT * FROM tasks ORDER BY seq, name')]
            grouped = defaultdict(list)
            for task in tasks:
                grouped[task['job']].append(task)
            now = time.time()
            # Finished history must not re-open hundreds of old study manifests every tick.
            progress = {j['id']: (Progress(1, 1) if j['state'] == 'done' else Progress()
                                  if j['state'] in TERMINAL else self.dashboard.job(j, grouped[j['id']], now))
                        for j in jobs}
            hosts = self.dashboard.hosts(tasks, self.dashboard.cpu())[1:]
            outlook = self.dashboard.outlook(jobs, tasks, now)
            gpus = self.dashboard.gpus(tasks, outlook)
            incoming = [p.stem for p in sorted((self.dashboard.paths.state / 'incoming').glob('*.json'))]
            self.jobs, self.tasks, self.progress = jobs, grouped, progress
            self.hosts, self.incoming, self.now = hosts, incoming, now
            self.gpus = gpus
            self.outlook = outlook
            self.error = ''
            self.reconcile()
        except (OSError, ValueError, sqlite3.Error) as error:
            self.error = f'Refresh failed; showing last snapshot: {error}'

    def visible(self):
        def matches(job):
            state = job['state']
            if self.filter == 0 and state in TERMINAL:
                return False
            if self.filter == 2 and state not in TERMINAL:
                return False
            if self.filter == 3 and state not in ('failed', 'rejected', 'aborted'):
                return False
            haystack = ' '.join(str(job.get(k) or '') for k in ('id', 'name', 'kind', 'state', 'reason'))
            haystack += ' ' + ' '.join(t['host'] or '' for t in self.tasks.get(job['id'], []))
            return self.query.casefold() in haystack.casefold()
        return [j for j in self.jobs if matches(j)]

    def reconcile(self):
        rows = self.visible()
        if self.selected not in {j['id'] for j in rows}:
            self.select(rows[0]['id'] if rows else None)
        self.task_index = min(self.task_index, max(0, len(self.mine()) - 1))

    def select(self, identifier):
        self.selected = identifier
        self.task_index = self.offset = 0

    def move(self, delta):
        rows = self.visible()
        if rows:
            index = next((i for i, j in enumerate(rows) if j['id'] == self.selected), 0)
            self.select(rows[max(0, min(len(rows) - 1, index + delta))]['id'])

    def job(self):
        return next((j for j in self.jobs if j['id'] == self.selected), None)

    def mine(self):
        return self.tasks.get(self.selected, [])

    def details(self):
        job = self.job()
        if not job:
            return [('Select a job to inspect its tasks, output and events.', 'muted')]
        mine = self.mine()
        if self.view == 2:
            records = []
            for line in tail(self.dashboard.paths.events, 262144):
                try:
                    event = json.loads(line)
                except ValueError:
                    continue
                if not isinstance(event, dict) or event.get('job') != job['id']:
                    continue
                fields = ' '.join(f'{k}={v}' for k, v in event.items()
                                  if k not in ('job', 'seq', 'ts', 't', 'event'))
                records.append((f"{event.get('ts', '?')}  {event.get('event', '?')}  {fields}", 'text'))
            return [('Recent events · newest first · local event tail', 'muted'), *reversed(records)] if records else [
                ('No matching events in the recent local event tail.', 'muted')]
        if self.view == 1:
            if not mine:
                return [('No tasks yet.', 'muted')]
            row = mine[self.task_index]
            spec = json.loads(row['spec'])
            root = Path(spec.get('outputs') or Path(job['out']) / row['name'])
            lines = [(f"Task {self.task_index + 1}/{len(mine)} · {row['name']} · [ / ] change task", 'accent'),
                     ('Local log tails · remote output appears after sync', 'muted')]
            for key in ('stderr', 'stdout'):
                path = Path((spec.get(key) or '{out}/' + key + '.log').replace('{out}', str(root)).replace('{job}', job['out']))
                if not path.is_absolute():
                    cwd = (spec.get('cwd') or str(root)).replace('{out}', str(root)).replace('{job}', job['out'])
                    path = Path(cwd) / path
                output = tail(path)[-100:]
                lines += [(f'{key.upper()} · {path}', 'title')]
                lines += [(s, 'text') for s in output] or [('No local output yet.', 'muted')]
            return lines
        spec = json.loads(job['spec'])
        counts = Counter(t['state'] for t in mine)
        lines = [(job['id'], 'accent'),
                 (f"{job['kind']} · {job['state']} · priority {job['priority']} · age {duration(self.now - job['submitted'])}", tone(job['state'])),
                 (self.progress[job['id']].label(), 'accent'),
                 ('Tasks: ' + (', '.join(f'{v} {k}' for k, v in counts.items()) or 'preparing'), 'text'),
                 (f"Output: {job['out']}", 'muted')]
        if job['reason']:
            lines.append((f"Reason: {job['reason']}", tone(job['state'])))
        if job['state'] in TERMINAL:
            lines += [(' '.join(tail(Path(job['out']) / 'DONE', 8192)), 'text')]
        lines += [(label, 'warn') for label in rule_labels(spec)]
        for index, row in enumerate(mine):
            task = json.loads(row['spec'])
            frozen = ' · PAUSED' if paused_info(row) else ' · FROZEN' if frozen_info(row) else ''
            location = f"{row['host'] or 'unassigned'}:{group_label(row['grp'])}"
            lines += [('', 'text'),
                      (f"{'▸' if index == self.task_index else ' '} {row['name']} · {row['state']}{frozen}", tone(row['state'])),
                      (f"  {location} · {task.get('threads', 1)} threads · {task.get('mem_gb', 1):g} GB · {task.get('lane') or ('quick' if task.get('quick') else 'normal')}", 'muted'),
                      ('  ' + self.dashboard.task(job, row, self.now).label(), 'text'),
                      ('  $ ' + shlex.join(task.get('argv', [])), 'muted')]
            if task.get('gpu'):
                lines.append(('  ' + gpu_label(task), 'accent'))
            if row['reason']:
                lines.append(('  ' + row['reason'], 'warn'))
        return lines

    def cancel(self, identifier):
        # Recheck the captured id, not the possibly changed selection or stale UI state.
        row = self.dashboard.store.one('SELECT state FROM jobs WHERE id=?', identifier)
        if row is None or row['state'] in TERMINAL:
            return 'Job already finished or disappeared; no cancel sent.'
        spool(self.dashboard.paths, 'control', dict(op='cancel', job=identifier), f'{time.time_ns()}-cancel')
        return f'Cancel queued for {identifier}'


HELP = [
    ('NAVIGATION', 'title'),
    ('↑ / ↓ or j / k     Select a job; scroll when details have focus', 'text'),
    ('Tab / Enter        Switch focus between jobs and details', 'text'),
    ('PgUp / PgDn        Move a page; Home / End jump to edges', 'text'),
    ('f                  Cycle Active / All / Finished / Failed', 'text'),
    ('/                  Search jobs by name, id, state, host or reason', 'text'),
    ('Esc                Clear search or leave a dialog', 'text'),
    ('', 'text'),
    ('INSPECTION', 'title'),
    ('1 / 2 / 3          Task details / log tails / job events', 'text'),
    ('[ / ]              Previous / next task for logs', 'text'),
    ('r                  Refresh immediately', 'text'),
    ('p                  Pause / resume automatic refresh', 'text'),
    ('c                  Cancel selected job (asks for y to confirm)', 'text'),
    ('?                  Toggle this help', 'text'),
    ('q                  Quit', 'text'),
    ('', 'text'),
    ('~ marks time-based estimates. ? means progress or ETA is unknown.', 'muted'),
    ('Memory and threads are labd allocations. Remote host load is cached.', 'muted'),
    ('Queued CPU thread-hours = threads × estimated wall hours for pending tasks.', 'muted'),
    ('GPU task-hours are per device; shared tasks overlap. These are not finish ETAs.', 'muted'),
    ('Queue totals ignore job filters; unestimated and unplanned work is shown separately.', 'muted'),
    ('GPU VRAM is a declared budget, not measured usage; paused tasks retain it.', 'muted'),
    ('Outlook schedules planned tasks on allowed hosts with CPU, L3, RAM and GPU slot limits.', 'muted'),
    ('CPU minimum is an optimistic floor: work / eligible capacity, and the longest task.', 'muted'),
    ('Logical threads are scheduling units, not physical cores; configured reserves are deducted.', 'muted'),
    ('Forecast bars run left to right from now to the same horizon on every host and GPU.', 'muted'),
    ('Unknown/overdue running work keeps its resources. Blocked tasks have no forecast start.', 'muted'),
    ('Known plan excludes untimed pending work. Future stages, transfers, preemption and live VRAM', 'muted'),
    ('admission can change the result. Forecast plots show allocations, not measured utilization.', 'muted'),
    ('Logs and events use bounded local tails; no remote probes are launched.', 'muted'),
]


class TerminalUI:
    def __init__(self, dashboard):
        self.model = Workspace(dashboard)
        self.focus = False
        self.paused = self.help = self.searching = False
        self.confirm = None
        self.message = ''
        self.colors = {}
        self.next_refresh = 0
        self.detail_lines = []
        self.detail_height = 1
        self.job_height = 1

    def setup(self):
        try:
            curses.curs_set(0)
        except curses.error:
            pass
        self.colors = {'title': curses.A_BOLD, 'accent': curses.A_BOLD, 'selected': curses.A_REVERSE,
                       'muted': curses.A_DIM, 'good': 0, 'warn': curses.A_BOLD, 'bad': curses.A_BOLD, 'text': 0}
        try:
            if curses.has_colors() and 'NO_COLOR' not in os.environ:
                curses.start_color()
                background = curses.COLOR_BLACK
                try:
                    curses.use_default_colors()
                    background = -1
                except curses.error:
                    pass
                palette = [('accent', curses.COLOR_CYAN, background), ('good', curses.COLOR_GREEN, background),
                           ('warn', curses.COLOR_YELLOW, background), ('bad', curses.COLOR_RED, background),
                           ('muted', curses.COLOR_WHITE, background), ('title', curses.COLOR_CYAN, background),
                           ('selected', curses.COLOR_BLACK, curses.COLOR_CYAN)]
                for i, (name, fg, bg) in enumerate(palette, 1):
                    curses.init_pair(i, fg, bg)
                    self.colors[name] = curses.color_pair(i) | (curses.A_BOLD if name in ('title', 'selected') else 0)
        except curses.error:
            pass

    def put(self, y, x, value, width, style='text'):
        height, columns = self.screen.getmaxyx()
        if y < 0 or y >= height or x < 0 or x >= columns - 1:
            return
        value = clip(value, min(width, columns - x - 1))
        try:
            self.screen.addstr(y, x, value, self.colors.get(style, 0))
        except curses.error:
            pass

    def panel(self, y, x, height, width, label, active=False):
        if height < 3 or width < 4:
            return
        style = 'accent' if active else 'muted'
        self.put(y, x, '┌' + '─' * (width - 2) + '┐', width, style)
        self.put(y, x + 2, f' {label} ', width - 4, 'title' if active else 'muted')
        for line in range(y + 1, y + height - 1):
            self.put(line, x, '│', 1, style)
            self.put(line, x + width - 1, '│', 1, style)
        self.put(y + height - 1, x, '└' + '─' * (width - 2) + '┘', width, style)

    def draw_jobs(self, y, x, height, width):
        model = self.model
        rows = model.visible()
        index = next((i for i, j in enumerate(rows) if j['id'] == model.selected), 0)
        capacity = max(1, (height - 2) // 3)
        self.job_height = capacity
        start = max(0, min(index - capacity // 2, len(rows) - capacity))
        self.panel(y, x, height, width, f'JOBS · {index + 1 if rows else 0}/{len(rows)}', not self.focus)
        if not rows:
            text = 'No matching jobs.' if model.query else 'No active jobs. Press f for history.'
            self.put(y + 2, x + 2, text, width - 4, 'muted')
        for i, job in enumerate(rows[start:start + capacity]):
            line = y + 1 + i * 3
            selected = job['id'] == model.selected
            name = job['name'] or job['id']
            self.put(line, x + 2, ('▸ ' if selected else '  ') + name, width - 4, 'selected' if selected else 'text')
            counts = Counter(t['state'] for t in model.tasks[job['id']])
            summary = f"  {job['state']} · {counts['running']} run / {counts['pending']} wait · P{job['priority']}"
            self.put(line + 1, x + 2, summary, width - 4, tone(job['state']))
            self.put(line + 2, x + 2, '  ' + model.progress[job['id']].label(), width - 4, 'muted')

    def draw_details(self, y, x, height, width):
        label = 'HELP' if self.help else '  '.join(f'{i + 1}:{name}' if i != self.model.view else f'[{i + 1}:{name}]'
                                                   for i, name in enumerate(VIEWS))
        self.panel(y, x, height, width, label, self.focus)
        wrapped = []
        for line, style in HELP if self.help else self.detail_lines:
            wrapped.extend((s, style) for s in textwrap.wrap(clean(line), max(1, width - 5),
                                                          replace_whitespace=False) or [''])
        self.detail_height = max(1, height - 2)
        self.model.offset = min(self.model.offset, max(0, len(wrapped) - self.detail_height))
        for i, (line, style) in enumerate(wrapped[self.model.offset:self.model.offset + self.detail_height]):
            self.put(y + 1 + i, x + 2, line, width - 4, style)
        if len(wrapped) > self.detail_height:
            self.put(y + height - 1, x + 2,
                     f' {self.model.offset + 1}–{min(len(wrapped), self.model.offset + self.detail_height)} / {len(wrapped)} · Tab to scroll ',
                     width - 4, 'muted')

    def draw(self):
        screen, model = self.screen, self.model
        screen.erase()
        height, columns = screen.getmaxyx()
        width = columns - 1
        if height < 16 or width < 49:
            self.put(0, 0, 'LAB · enlarge terminal to 50 × 16', width, 'title')
            self.put(2, 0, 'q quit · lab top --once for plain text', width, 'muted')
            screen.refresh()
            return
        active = sum(j['state'] not in TERMINAL for j in model.jobs)
        tasks = [t for group in model.tasks.values() for t in group]
        running = sum(t['state'] == 'running' and not frozen_info(t) for t in tasks)
        waiting = sum(t['state'] == 'pending' for t in tasks)
        self.put(0, 1, f'LAB / control room     {active} active · {running} running · {waiting} waiting', width - 2, 'title')
        clock = time.strftime('%H:%M:%S', time.localtime(model.now)) if model.now else '--:--:--'
        self.put(1, 1, f"{'PAUSED' if self.paused else 'REFRESH 2s'} · snapshot {clock} · ~ estimate · ? help", width - 2, 'muted')
        summary_lines = model.outlook.summary() if model.outlook else queued_workload(model.jobs, tasks, width - 4)
        summary = [(s, 'title' if i == 0 else 'muted') for i, s in enumerate(summary_lines)]
        gpus = [(s, 'warn' if 'HELD' in s or 'fault watch:' in s or 'Hold:' in s else 'accent')
                for s in model.gpus]
        hosts = ([(s, 'accent') for s in model.outlook.cpu_lines()] if model.outlook else
                 [(s, 'accent' if ' up ' in s else 'warn') for s in model.hosts])
        # Wide terminals use the horizontal room rather than stacking every metric.
        if width >= 180:
            column_width = (width - 10) // 3
            blocks = [[('QUEUE OUTLOOK', 'muted'), *summary],
                      [('CPU CAPACITY / FORECAST', 'muted'), *hosts], [('GPU LANES / FORECAST', 'muted'), *gpus]]
            prefix = []
        elif width >= 110:
            column_width = (width - 7) // 2
            blocks = [[('CPU CAPACITY / FORECAST', 'muted'), *hosts], [('GPU LANES / FORECAST', 'muted'), *gpus]]
            prefix = summary[:2] + [(' · '.join(s for s, _ in summary[2:]), 'muted')]
        else:
            column_width = width - 4
            blocks = [summary + gpus + (hosts if height >= 22 else [])]
            prefix = []
        header = [[(2, part, width - 4, style)] for text, style in prefix
                  for part in textwrap.wrap(clean(text), width - 4)]
        prefix_rows = len(header)
        for column, block in enumerate(blocks):
            row = prefix_rows
            for text, style in block:
                for part in textwrap.wrap(clean(text), column_width) or ['']:
                    if row == len(header):
                        header.append([])
                    header[row].append((2 + column * (column_width + 3), part, column_width, style))
                    row += 1
        limit = height - 12  # Leave five pane rows for a full job entry, even at 50 × 16.
        if len(header) > limit:
            header = header[:limit - 1] + [[(2, f'+ {len(header) - limit + 1} status rows · lab top --once', width - 4, 'muted')]]
        for i, cells in enumerate(header):
            for x, line, room, style in cells:
                self.put(3 + i, x, line, room, style)
        toolbar = 3 + len(header)
        tabs = '  '.join(f'[{name}]' if i == model.filter else name for i, name in enumerate(FILTERS))
        self.put(toolbar, 1, tabs + (f'   / {model.query}' if model.query else '   / search'), width - 2, 'title')
        y, available = toolbar + 1, height - toolbar - 4
        if width >= 110:
            left = max(42, min(60, width * 2 // 5))
            self.draw_jobs(y, 0, available, left)
            self.draw_details(y, left + 1, available, width - left - 1)
        elif height >= 30:
            top = min(max(8, available // 2), 14)
            self.draw_jobs(y, 0, top, width)
            self.draw_details(y + top, 0, available - top, width)
        elif self.focus or self.help:
            self.draw_details(y, 0, available, width)
        else:
            self.draw_jobs(y, 0, available, width)
        message = model.error or self.message
        if not message and model.incoming:
            message = f"{len(model.incoming)} spooled, waiting for labd: " + ', '.join(model.incoming)
        self.put(height - 3, 1, message or 'Threads / memory = labd allocations · remote host load is cached', width - 2,
                 'warn' if model.error else 'muted')
        if self.confirm:
            footer = f'CANCEL {self.confirm}?  y confirm · any other key dismiss'
        elif self.searching:
            footer = f'Search: {model.query}▏  Enter apply · Esc clear'
        else:
            footer = ('↑↓ move  Tab focus  f filter  / search  1–3 view  c cancel  ? help  q quit'
                      if width >= 76 else '↑↓ move  Tab focus  / search  ? help  q quit')
        self.put(height - 2, 1, footer, width - 2, 'warn' if self.confirm else 'accent')
        screen.refresh()

    def key(self, key):
        model = self.model
        if self.confirm:
            identifier, self.confirm = self.confirm, None
            if key == 'y':
                try:
                    self.message = model.cancel(identifier)
                except (OSError, ValueError, sqlite3.Error) as error:
                    self.message = f'Cancel failed: {error}'
                self.next_refresh = 0
            return True
        if self.searching:
            if key in ('\n', '\r', curses.KEY_ENTER):
                self.searching = False
            elif key == '\x1b':
                model.query, self.searching = '', False
            elif key in ('\x7f', '\b', curses.KEY_BACKSPACE):
                model.query = model.query[:-1]
            elif isinstance(key, str) and key.isprintable():
                model.query += key
            model.reconcile()
            return True
        if key in ('q', 'Q'):
            return False
        if key == '?':
            self.help = not self.help
            self.focus = self.help
            model.offset = 0
        elif key == '\x1b':
            self.help = False
            model.query = ''
            model.reconcile()
        elif key in ('\t', '\n', '\r', curses.KEY_ENTER):
            self.focus = not self.focus
        elif key == '/':
            self.searching = True
        elif key == 'f':
            model.filter = (model.filter + 1) % len(FILTERS)
            model.reconcile()
        elif key in ('1', '2', '3'):
            model.view, model.offset = int(key) - 1, 0
            self.focus, self.help = True, False
        elif key in ('[', ']'):
            model.task_index = max(0, min(len(model.mine()) - 1, model.task_index + (1 if key == ']' else -1)))
            model.offset = 0
        elif key in ('j', 'k', curses.KEY_DOWN, curses.KEY_UP, curses.KEY_NPAGE, curses.KEY_PPAGE,
                     curses.KEY_HOME, curses.KEY_END):
            delta = 1 if key in ('j', curses.KEY_DOWN, curses.KEY_NPAGE, curses.KEY_END) else -1
            if key in (curses.KEY_NPAGE, curses.KEY_PPAGE):
                delta *= self.detail_height if self.focus else self.job_height
            if key in (curses.KEY_HOME, curses.KEY_END):
                delta *= 10**9
            if self.focus:
                model.offset = max(0, model.offset + delta)
            else:
                model.move(delta)
        elif key == 'p':
            self.paused = not self.paused
            self.next_refresh = 0
        elif key == 'r':
            model.refresh()
            self.next_refresh = time.monotonic() + 2
        elif key == 'c':
            job = model.job()
            if job and job['state'] not in TERMINAL:
                self.confirm = job['id']
            else:
                self.message = 'Select an active job to cancel.'
        return True

    def run(self, screen):
        self.screen = screen
        self.setup()
        screen.timeout(200)
        screen.keypad(True)
        while True:
            now = time.monotonic()
            if not self.paused and now >= self.next_refresh:
                self.model.refresh()
                self.detail_lines = self.model.details()
                self.next_refresh = now + 2
            self.draw()
            try:
                key = screen.get_wch()
            except curses.error:
                continue
            if not self.key(key):
                break
            self.detail_lines = self.model.details()
