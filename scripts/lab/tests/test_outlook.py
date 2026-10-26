"""Small, hand-calculated schedules and honest uncertainty in the read-only forecast."""
import math

from labkit.core import Task
from labkit.hosts import Host
from labkit.outlook import Work, hours_label, project


def host(name='desktop', cpus=4, **kwargs):
    return Host(name=name, cpus=cpus, max_cpu_fraction=1, reserve_cpus=0,
                max_mem_gb=16, **kwargs)


def work(name, hours, state='pending', placed=None, problem='', suspended=False, **kwargs):
    return Work(('job', name), Task(name, ['true'], **kwargs), state, hours,
                placed, priority=kwargs.get('priority', 0), problem=problem, suspended=suspended)


def test_affinity_and_parallel_capacity_determine_wall_time():
    hosts = {'desktop': host(), 'eidolon': host('eidolon', kind='ssh')}
    plan = project([work('local', 4, threads=4, hosts=['desktop'], priority=10),
                    work('flex1', 2, threads=4), work('flex2', 2, threads=4)], hosts)
    assert plan.finish_h == 4
    assert plan.floor_h == 4
    assert plan.queued_h == 32
    assert not plan.issues
    assert [(s.host, s.start, s.end) for s in plan.spans if s.work.key[1] == 'local'] == [('desktop', 0, 4)]
    assert all(s.host == 'eidolon' for s in plan.spans if s.work.key[1].startswith('flex'))


def test_reserves_speed_and_memory_change_projection():
    machine = host(cpus=8, speed=2)
    machine.reserve_cpus = 4
    plan = project([work('a', 4, threads=2, mem_gb=10), work('b', 4, threads=2, mem_gb=10)],
                   {'desktop': machine})
    assert plan.finish_h == 4  # CPU fits both, RAM forces two 2-hour runs.
    assert plan.floor_h == 2
    assert machine.usable == 4


def test_unknown_runner_keeps_capacity_and_known_dependency_does_not_jump_it():
    hosts = {'desktop': host(), 'eidolon': host('eidolon', kind='ssh')}
    plan = project([work('running', None, 'running', 'desktop', threads=4, problem='over estimate'),
                    work('local', 2, threads=4, hosts=['desktop']),
                    work('remote', 1, threads=4, hosts=['eidolon']),
                    work('unknown', None), work('dependent', 1, deps=['unknown'])], hosts)
    assert plan.issues == {'over estimate': 1, 'unestimated': 1, 'blocked': 2}
    assert plan.initial == {'desktop': 4, 'eidolon': 0}
    assert plan.finish_h == 1
    assert math.isinf(plan.spans[0].end)
    assert plan.trace('desktop') == '█' * 24
    assert plan.summary()[0].startswith('Finish unknown')


def test_paused_gpu_retains_vram_and_memory_but_releases_cpu():
    plan = project([work('paused', None, 'running', 'desktop', problem='paused/frozen', suspended=True,
                         gpu=True, threads=4, mem_gb=12),
                    work('cpu', 1, threads=4, mem_gb=1),
                    work('gpu', 1, gpu=True), work('ram', 1, mem_gb=8)], {'desktop': host()})
    assert plan.initial['desktop'] == 0
    assert plan.finish_h == 1
    assert plan.issues['blocked'] == 2
    assert plan.trace('desktop', '5090') == '█' * 24
    assert 'RAM 12/16G' in '\n'.join(plan.cpu_lines())


def test_gpu_phases_stay_with_prebuild_and_exclusive_timing_waits():
    hosts = {'desktop': host(), 'eidolon': host('eidolon', cpus=16, kind='ssh')}
    tasks = [work('build', 1, threads=2, meta={'prebuild_for': 'run'}),
             work('run', 2, gpu=True, gpu_share=True, vram_gb=2, deps=['build'], meta={'prebuild': 'build'}),
             work('timing', .5, gpu=True, deps=['run'], meta={'timing_for': 'run'}),
             work('peer', 4, 'running', 'desktop', gpu=True, gpu_share=True, vram_gb=2)]
    plan = project(tasks, hosts)
    spans = {s.work.key[1]: s for s in plan.spans}
    assert spans['build'].host == spans['run'].host == spans['timing'].host == 'desktop'
    assert spans['run'].start == 1
    assert spans['timing'].start == 4
    assert plan.finish_h == 4.5


def test_offline_host_gpu_hold_and_l3_limits_do_not_disappear():
    desktop = host(cpus=8, groups=[[0, 1, 2, 3], [4, 5, 6, 7]])
    remote = host('eidolon', up=False, kind='ssh')
    plan = project([work('big', 1, threads=6, l3=True),
                    work('remote', 1, hosts=['eidolon']), work('held', 1, gpu=True)],
                   {'desktop': desktop, 'eidolon': remote}, holds={('desktop', '5090')})
    assert plan.issues['blocked'] == 3
    assert not plan.spans
    assert 'DOWN' in '\n'.join(plan.cpu_lines())


def test_trace_averages_a_short_burst_instead_of_missing_it():
    plan = project([work('burst', .01, threads=4)], {'desktop': host()})
    trace = plan.trace('desktop', width=10)
    assert trace == '▁' + '·' * 9
    assert hours_label(None) == '?'
    assert hours_label(16) == '16.0h'


def test_untimed_queue_has_no_zero_hour_promise():
    plan = project([work('unknown', None)], {'desktop': host()})
    assert plan.summary()[0] == 'Finish unknown'
    assert plan.summary()[1] == 'Queued CPU minimum ? (work or capacity unknown)'
    assert '+ ?' in plan.summary()[2]
