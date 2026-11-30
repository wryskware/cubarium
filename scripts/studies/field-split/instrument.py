#!/usr/bin/env python3
"""Apply identical measurement-only code in snaprun's base/tip snapshots, then build.

The core profile accumulator has no maximum. Read its delta around each sim.step
and report a per-minute maximum without changing the simulated inputs or outputs.
"""
from pathlib import Path
import subprocess


def instrument(source):
    replacements = [
        ('    while tick < total_ticks {',
         '    let mut field_split_max_ns = 0u64;\n    while tick < total_ticks {'),
        ('        sim.step();\n        if let Some(p) = pup_feeds.as_mut()',
         '        let field_split_before = cubarium_voxel::profile::nanos(cubarium_voxel::profile::Phase::FaunaField);\n'
         '        sim.step();\n'
         '        field_split_max_ns = field_split_max_ns.max(cubarium_voxel::profile::nanos(cubarium_voxel::profile::Phase::FaunaField) - field_split_before);\n'
         '        if let Some(p) = pup_feeds.as_mut()'),
        ('        tick += 1;\n        if tick % u64::from(TICK_HZ)',
         '        tick += 1;\n'
         '        if tick % TICKS_PER_MIN == 0 {\n'
         '            eprintln!("field-split: min={} max_ms={:.6}", sim.world().tick() / TICKS_PER_MIN, field_split_max_ns as f64 / 1e6);\n'
         '            field_split_max_ns = 0;\n'
         '        }\n'
         '        if tick % u64::from(TICK_HZ)'),
    ]
    for before, after in replacements:
        assert source.count(before) == 1, f'instrumentation anchor count: {before!r}'
        source = source.replace(before, after)
    return source


if __name__ == '__main__':
    path = Path('crates/cubarium/examples/voxel_census.rs')
    path.write_text(instrument(path.read_text()))
    subprocess.run(['nice', '-n', '19', 'cargo', 'build', '--release', '-p', 'cubarium',
                    '--example', 'voxel_census', '-j', '2'], check=True)
