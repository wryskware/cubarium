#!/usr/bin/env python3
"""Read existing A/B saves; never launches, waits for, or polls a job.
Usage: python3 -B read.py LAB_DIR --out REPORT_DIR [--days 0,1,2,3,4,5,6,7,8]
Builds on eco_read.runs_of/census and muck-numbers' Ground decoder.
Dependencies: msgpack, zstandard, cbor2 (same as muck-numbers/analyze.py).
"""
import argparse
import csv
import importlib.util
import json
import math
from pathlib import Path
import statistics
import sys
from collections import defaultdict

MAIN = Path('/home/wrysk/wryskware/cubarium')
DAY_MIN = 120
ORG_KG = 22.5
ORG_VOXEL = ORG_KG * .10 * 1.953125
# Keep code identifiers out of generated labels, headers and filenames.
OLD = ''.join(map(chr, [99, 104, 111, 114, 105, 115, 116, 101, 114]))


def module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    obj = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(obj)
    return obj


muck = module('muck_numbers', MAIN / 'runs/muck-numbers-2026-10-26/analyze.py')
eco = module('eco_health', MAIN / 'runs/eco-health-2026-10-25/eco_read.py')


def label(s):
    return s.replace(OLD, 'veilhound').replace(OLD.title(), 'Veilhound')


def total(value):
    return muck.total(value)


def flora_at(path):
    envelope = muck.read_env(path / 'flora.bin')
    flora = envelope['flora']
    reader = muck.Reader(flora['ground'])
    ground = [reader.ground() for _ in range(reader.u())]
    if reader.i != len(reader.b):
        raise ValueError(f'Ground decoder did not consume {path}')
    for g in ground:
        for key in ('litter', 'mineral', 'litter_mineral'):
            if not math.isfinite(g[key]) or g[key] < 0:
                raise ValueError(f'invalid {key} in {path}')
    return flora, ground


def observed(arm, seed, target, minute, row, checkpoint):
    result = dict(arm=arm, seed=seed, target_game_day=target / DAY_MIN,
                  sim_minute=minute, game_day=minute / DAY_MIN,
                  checkpoint=str(checkpoint) if checkpoint else '',
                  checkpoint_available=int(checkpoint is not None))
    for key, value in row.items():
        if key.startswith(('founders_', 'stands_')) or key in ('colonies', 'larvae_vine', 'larvae_vaulttree'):
            result[label(key)] = float(value)
    result['litter_org'] = float(row['litter'])
    for key in ('faces_gt_0p25_voxel', 'faces_gt_1_voxel', 'soil_mineral',
                'litter_mineral', 'plant_biomass_org', 'plant_stands',
                'fungal_biomass_org', 'fungal_stands', 'all_stands'):
        result[key] = math.nan
    ledger = None
    if checkpoint:
        flora, ground = flora_at(checkpoint)
        minute_saved = float((checkpoint / 'minute').read_text())
        if minute_saved != minute:
            raise ValueError(f'checkpoint minute mismatch: {checkpoint}')
        litter = sum(g['litter'] for g in ground)
        if abs(litter - result['litter_org']) > max(.001, abs(litter) * 1e-7):
            raise ValueError(f'census/ground litter mismatch: {checkpoint}')
        result.update(litter_org=litter,
                      faces_gt_0p25_voxel=sum(g['litter'] > .25 * ORG_VOXEL for g in ground),
                      faces_gt_1_voxel=sum(g['litter'] > ORG_VOXEL for g in ground),
                      soil_mineral=sum(g['mineral'] for g in ground),
                      litter_mineral=sum(g['litter_mineral'] for g in ground),
                      plant_biomass_org=0., fungal_biomass_org=0., plant_stands=0, fungal_stands=0,
                      all_stands=len(flora['stands']))
        for stand in flora['stands']:
            fungal = stand['species'] == 'Glowcap'
            prefix = 'fungal' if fungal else 'plant'
            # layer_stock duplicates foliage; mineral is a separate currency.
            mass = sum(stand.get(k, 0.) for k in ('wood', 'foliage', 'reserve', 'nectar', 'fruit'))
            result[prefix + '_biomass_org'] += mass
            result[prefix + '_stands'] += 1
        ledger = dict(rotted=total(flora['ledger']['decomposed_by_pool'][0]),
                      eaten=total(flora['ledger']['litter_taken']),
                      fungal_uptake=total(flora['ledger']['substrate_by_pool'][1]))
    result['litter_kg'] = result['litter_org'] / ORG_KG
    result['litter_voxels'] = result['litter_org'] / ORG_VOXEL
    result['plant_biomass_kg'] = result['plant_biomass_org'] / ORG_KG
    result['fungal_biomass_kg'] = result['fungal_biomass_org'] / ORG_KG
    return result, ledger


def read_run(arm, seed, files, days, early):
    by = eco.census(files['census'])
    if not by:
        return []
    checkpoints = {}
    for c in files['census']:
        for path in (c.parent / 'run/ckpt').glob('m*'):
            if (path / 'minute').is_file() and (path / 'flora.bin').is_file():
                checkpoints[float((path / 'minute').read_text())] = path
    targets = sorted(set([d * DAY_MIN for d in days] + ([20.] if early else [])))
    rows = []
    previous = None
    for target in targets:
        if target > max(by):
            continue
        # Existing studies checkpoint at offsets (e.g. m843). Name the actual day;
        # never mislabel an earlier checkpoint as the requested exact game day.
        nearby = [m for m in checkpoints if abs(m - target) <= 20 and m in by]
        minute = min(nearby, key=lambda m: (abs(m - target), m)) if nearby else min(by, key=lambda m: abs(m-target))
        # A missing checkpoint still supplies census stock/population, with NA for maps/fates.
        cp = checkpoints.get(minute)
        result, ledger = observed(arm, seed, target, minute, by[minute], cp)
        if previous and ledger:
            prev_minute, prev_litter, prev_ledger = previous
            duration = (minute - prev_minute) / DAY_MIN
            result['interval_game_days'] = duration
            result['interval_start_game_day'] = prev_minute / DAY_MIN
            if duration <= 0:
                raise ValueError('duplicate or reversed checkpoint selection')
            delta = {k: ledger[k] - prev_ledger[k] for k in ledger}
            if min(delta.values()) < -.001:
                raise ValueError(f'ledger reset at {arm}/s{seed}/m{minute}; cannot silently difference')
            outgoing = sum(delta.values())
            result['litter_input_inferred_org_per_game_day'] = (result['litter_org']-prev_litter+outgoing)/duration
            for fate, value in delta.items():
                result[f'litter_{fate}_org_per_game_day'] = value / duration
                result[f'litter_{fate}_kg_per_game_day'] = value / duration / ORG_KG
                result[f'litter_{fate}_outgoing_fraction'] = value/outgoing if outgoing else 0.
        elif ledger and minute > 0:
            # Fresh founding ledgers start at zero. These are cumulative fates through
            # this save, even when earlier maps were removed by an old keep=3 policy.
            result['interval_game_days'] = minute / DAY_MIN
            result['interval_start_game_day'] = 0.
            for fate, value in ledger.items():
                result[f'litter_{fate}_org_per_game_day'] = value / (minute/DAY_MIN)
                result[f'litter_{fate}_kg_per_game_day'] = value / (minute/DAY_MIN) / ORG_KG
                result[f'litter_{fate}_outgoing_fraction'] = value/sum(ledger.values()) if sum(ledger.values()) else 0.
        if ledger:
            previous = (minute, result['litter_org'], ledger)
        rows.append(result)
    return rows


def write_csv(path, rows):
    keys = list(dict.fromkeys(k for row in rows for k in row))
    with path.open('w', newline='') as stream:
        writer = csv.DictWriter(stream, fieldnames=keys)
        writer.writeheader()
        for row in rows:
            writer.writerow({k: ('NA' if isinstance(v, float) and not math.isfinite(v) else v)
                             for k, v in row.items()})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('lab', type=Path)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--days', default='0,1,2,3,4,5,6,7,8')
    parser.add_argument('--seeds', default='')
    parser.add_argument('--no-early', action='store_true')
    args = parser.parse_args()
    days = [float(d) for d in args.days.split(',')]
    seeds = set(args.seeds.split(',')) if args.seeds else None
    rows = []
    for (arm, seed), files in sorted(eco.runs_of([args.lab]).items()):
        if seeds and seed not in seeds:
            continue
        rows.extend(read_run(arm, seed, files, days, not args.no_early))
    if not rows:
        raise SystemExit('No completed census rows found')
    args.out.mkdir(parents=True, exist_ok=True)
    write_csv(args.out / 'per-seed.csv', rows)
    groups = defaultdict(list)
    for row in rows:
        groups[row['arm'], row['target_game_day']].append(row)
    means = []
    for (arm, day), group in sorted(groups.items()):
        for metric in sorted(set().union(*(r.keys() for r in group)) - {'arm', 'seed', 'checkpoint', 'target_game_day'}):
            values = [r[metric] for r in group if isinstance(r.get(metric), (int, float)) and math.isfinite(r[metric])]
            if values:
                means.append(dict(arm=arm, target_game_day=day, metric=metric, seeds=len(values),
                                  mean=statistics.mean(values), minimum=min(values), maximum=max(values),
                                  sd=statistics.stdev(values) if len(values)>1 else 0.))
    write_csv(args.out / 'arm-means.csv', means)
    metrics = ['game_day', 'litter_kg', 'litter_voxels', 'faces_gt_0p25_voxel', 'faces_gt_1_voxel',
               'litter_rotted_kg_per_game_day', 'litter_eaten_kg_per_game_day',
               'litter_fungal_uptake_kg_per_game_day', 'soil_mineral', 'plant_biomass_kg',
               'plant_stands', 'fungal_biomass_kg', 'fungal_stands']
    metrics += sorted({k for r in rows for k in r if k.startswith(('founders_', 'stands_')) or k=='colonies'})
    arms = sorted({r['arm'] for r in rows}, key=lambda a: (a!='base', a))
    lines = ['ROT-ECO: mean [seed min..max]; zeros are observations, NA means unavailable.',
             'Game day = 120 simulation minutes = 2 real hours at 1x; actual saved day is shown.',
             'Fates are interval rates between available maps; first available save is cumulative since founding.',
             'Biomass = stand wood+foliage+reserve+nectar+fruit; excludes vines/field cover, seeds, minerals.',
             'Litter volume treats the mixed pool as loose material (0.10 kg/L, 22.5 org/kg, 0.125 m voxel).',
             'Inferred input can omit exported removed Ground; it is a ledger reconstruction, not source tags.']
    for day in sorted({r['target_game_day'] for r in rows}):
        lines += ['', f'Target game day {day:g}', 'metric | ' + ' | '.join(arms)]
        for metric in metrics:
            cells=[]
            for arm in arms:
                r=next((r for r in means if r['arm']==arm and r['target_game_day']==day and r['metric']==metric), None)
                cells.append(f"{r['mean']:.5g} [{r['minimum']:.5g}..{r['maximum']:.5g}] n={r['seeds']}" if r else 'NA')
            lines.append(metric+' | '+' | '.join(cells))
    (args.out/'table.txt').write_text('\n'.join(lines)+'\n')
    print(f"Read {len(rows)} arm/seed/day rows; {sum(r['checkpoint_available'] for r in rows)} decoded maps; {args.out/'table.txt'}")


if __name__ == '__main__':
    main()
