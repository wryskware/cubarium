"""Dashboard interaction, rendering bounds and CLI installation on throwaway state."""
import contextlib
import io
import json
from pathlib import Path
import tempfile
from unittest.mock import patch

import pytest

from labkit.cli import main
from labkit.store import Paths, Store
from labkit.top import Dashboard
from labkit.tui import TerminalUI, Workspace, clip, tail


@pytest.fixture
def workspace(request):
    temp = tempfile.TemporaryDirectory(prefix='.tui-test-', dir=Path(__file__).resolve().parents[3])
    request.addfinalizer(temp.cleanup)
    root = Path(temp.name)
    paths = Paths(root / 'state', root / 'cache', root / 'runs', root / 'hosts.toml')
    paths.hosts.write_text('[hosts.desktop]\nkind="local"\ncpus=8\nmax_mem_gb=16\n')
    store = Store(paths)
    for name, state, submitted in [('alpha', 'running', 1), ('beta', 'running', 2), ('old', 'failed', 0)]:
        out = paths.runs / name
        out.mkdir()
        store.x('INSERT INTO jobs(id,name,kind,state,spec,out,submitted) VALUES(?,?,?,?,?,?,?)',
                name, name, 'command', state, '{}', str(out), submitted)
        store.x('INSERT INTO tasks(job,name,seq,state,spec,host) VALUES(?,?,?,?,?,?)',
                name, 'run', 0, state, json.dumps({'argv': ['echo', 'hello'], 'outputs': str(out),
                                                'threads': 2, 'mem_gb': 3}), 'desktop')
    dashboard = Dashboard(paths)
    model = Workspace(dashboard)
    model.refresh()
    yield model, store
    dashboard.close()
    store.db.close()


def test_selection_filter_and_refresh(workspace):
    model, store = workspace
    assert model.selected == 'beta'
    model.move(1)
    assert model.selected == 'alpha'
    model.refresh()
    assert model.selected == 'alpha'
    model.query = 'DESKTOP'
    assert len(model.visible()) == 2
    model.query = 'beta'
    model.reconcile()
    assert model.selected == 'beta'
    model.query, model.filter = '', 3
    model.reconcile()
    assert model.selected == 'old'
    model.filter = 0
    model.reconcile()
    store.x("UPDATE jobs SET state='done' WHERE id='beta'")
    model.refresh()
    assert model.selected == 'alpha'


def test_logs_events_and_bounded_reads(workspace, tmp_path):
    model, _ = workspace
    root = Path(model.job()['out'])
    (root / 'stderr.log').write_text('diagnostic\n')
    (root / 'stdout.log').write_text('x' * 100000 + '\nrecent output\n')
    assert tail(root / 'stdout.log', 100) == ['recent output']
    model.view = 1
    text = '\n'.join(line for line, _ in model.details())
    assert 'diagnostic' in text and 'recent output' in text
    model.dashboard.paths.events.write_text('\n'.join([
        json.dumps(dict(job='alpha', event='other-job')),
        'partial invalid json', json.dumps(dict(job='beta', event='started', ts='12:00'))]) + '\n')
    model.view = 2
    text = '\n'.join(line for line, _ in model.details())
    assert 'started' in text and 'other-job' not in text


def test_cancel_requires_confirmation_and_rechecks_state(workspace):
    model, store = workspace
    ui = TerminalUI(model.dashboard)
    ui.model = model
    control = model.dashboard.paths.state / 'control'
    ui.key('c')
    assert not list(control.iterdir())
    ui.key('n')
    assert not list(control.iterdir())
    ui.key('c')
    model.select('alpha')  # confirmation captures the original id
    ui.key('y')
    payloads = [json.loads(p.read_text()) for p in control.iterdir()]
    assert payloads == [dict(op='cancel', job='beta')]
    ui.key('c')
    store.x("UPDATE jobs SET state='done' WHERE id='alpha'")
    ui.key('y')
    assert len(list(control.iterdir())) == 1
    assert 'already finished' in ui.message


@pytest.mark.parametrize('height,width', [(8, 30), (16, 50), (24, 80), (40, 80),
                                         (16, 140), (30, 140), (24, 180), (24, 200)])
def test_render_and_navigation_fit_terminal(workspace, height, width):
    model, _ = workspace
    model.gpus = ['GPU desktop-5090 shared 1/3 · VRAM budget 4 GiB',
                  'GPU desktop-5080 HELD', '  Hold: kernel · test Xid',
                  'GPU eidolon-3070 OPEN · idle']
    drawn = []
    positions = []

    class Screen:
        def getmaxyx(self):
            return height, width

        def erase(self):
            drawn.clear()
            positions.clear()

        def addstr(self, y, x, line, attr=0):
            assert 0 <= y < height and 0 <= x < width
            assert x + len(line) < width
            assert '\x1b' not in line
            drawn.append(line)
            positions.append((y, x, line))

        def refresh(self):
            pass

    ui = TerminalUI(model.dashboard)
    ui.model, ui.screen = model, Screen()
    for key in ('j', '\t', '2', '3', '?', '\x1b', '/', 'a', '\n', 'f'):
        ui.key(key)
        ui.detail_lines = model.details()
        ui.draw()
        assert drawn
        if height >= 16 and width >= 50:
            assert any('Finish unknown' in line for line in drawn)
            assert any('Queued CPU minimum' in line for line in drawn)
        if width >= 200:
            queue_row = next(y for y, x, line in positions if line.startswith('Finish unknown'))
            assert any(y == queue_row and x > width // 4 and line.startswith('desktop ')
                       for y, x, line in positions)
            assert any(y == queue_row and x > width // 2 and line.startswith('GPU desktop-5090')
                       for y, x, line in positions)


def test_task_inspector_gpu_mode_vram_and_timing(workspace):
    model, store = workspace
    spec = dict(argv=['true'], gpu='5090', gpu_share=False, vram_gb=4,
                meta=dict(timing_for='run'), timeout_h=.25)
    store.x('UPDATE tasks SET spec=? WHERE job=?', json.dumps(spec), 'beta')
    model.refresh()
    text = '\n'.join(line for line, _ in model.details())
    assert 'GPU 5090 exclusive · VRAM budget 4 GiB · timing phase; 15 min cap' in text
    model.query, model.filter = 'old', 2
    model.reconcile()
    # The global resource snapshot does not depend on job selection or filtering.
    assert any('desktop-5090 exclusive' in line for line in model.gpus)


def test_clip_wide_text_and_control_characters():
    assert clip('界界x', 3) == '界'
    assert clip('a\x1bb\u202ec', 10) == 'a b c'


def test_default_command_and_install_cli(tmp_path):
    with patch('labkit.cli.cmd_top', return_value=0) as top:
        assert main([]) == 0
        assert top.call_args.args[0].once is False
    directory = tmp_path / 'bin'
    with contextlib.redirect_stdout(io.StringIO()):
        assert main(['install-cli', '--bin-dir', str(directory)]) == 0
        link = directory / 'lab'
        assert link.is_symlink() and link.resolve().is_file()
        assert main(['install-cli', '--bin-dir', str(directory)]) == 0
    link.unlink()
    link.write_text('another tool')
    with contextlib.redirect_stderr(io.StringIO()):
        assert main(['install-cli', '--bin-dir', str(directory)]) == 1
    assert link.read_text() == 'another tool'
