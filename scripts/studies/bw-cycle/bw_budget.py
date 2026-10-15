#!/usr/bin/env python3
"""BW-CYCLE reader: the bellwing life-cycle budget from one labd job directory.

Usage: bw_budget.py JOBDIR [--stage full] [--arms branch,main] [--seeds 1-8] [--win 240,480]
  JOBDIR/<stage>/<arm>/s<N>/{census.csv,vitals/life.csv}. Prints per seed and the seed median:
  adults A and larvae L (window means), eggs/h, eggs per adult-hour f, emergence E/h, larval
  fate shares (background, seedporter, browser, starved, host, emerged), adult deaths per
  adult-hour by cause, nectar standing stock and bloomcrowns holding nectar, larval leaf eaten, seedporter larvae/h.
  Steady state: A* = E/mu_a, R0 = f * s / mu_a (s = emerged / larval exits).
"""
import csv, sys, os, argparse, statistics as st, collections as C

def census(p):
    rd = csv.reader(open(p)); h = next(rd); rows = []
    for r in rd:
        d = {}
        for k, v in zip(h, r):
            if k not in d: d[k] = v
        rows.append(d)
    return rows

def f(r, k):
    try: return float(r.get(k) or 0)
    except ValueError: return 0.0

def at(rows, m):
    best = None
    for r in rows:
        if f(r, 'sim_min') <= m + 1e-9: best = r
    return best

def seeds_of(s):
    out = []
    for part in s.split(','):
        a, _, b = part.partition('-'); out += list(range(int(a), int(b or a) + 1))
    return out

LEDGER = ['larva_eggs_in', 'larvae_emerged', 'larva_died_background', 'larva_eaten_seedporter',
          'larva_eaten_browser', 'larva_died_starved', 'larva_died_host', 'larva_leaf_eaten',
          'larva_eaten_seedporter_organic', 'eggs_laid_bellwing']
FATES = [('bg', 'larva_died_background'), ('sp', 'larva_eaten_seedporter'), ('brw', 'larva_eaten_browser'),
         ('starv', 'larva_died_starved'), ('host', 'larva_died_host'), ('emerg', 'larvae_emerged')]

def read_seed(d, w0, w1):
    rows = census(d + '/census.csv')
    end = f(rows[-1], 'sim_min')
    if end < w1 - 1: return None
    win = [r for r in rows if w0 <= f(r, 'sim_min') <= w1]
    a, b = at(rows, w0), at(rows, w1); hours = (f(b, 'sim_min') - f(a, 'sim_min')) / 60
    o = {}
    o['A'] = st.mean(f(r, 'founders_bellwing') for r in win)
    o['A_min'] = min(f(r, 'founders_bellwing') for r in win); o['A_max'] = max(f(r, 'founders_bellwing') for r in win)
    o['L'] = st.mean(f(r, 'larvae_vine') + f(r, 'larvae_vaulttree') for r in win)
    o['L_vt'] = st.mean(f(r, 'larvae_vaulttree') for r in win)
    o['SP'] = st.mean(f(r, 'founders_seedporter') for r in win)
    o['LJ'] = st.mean(f(r, 'founders_lanternjaw') for r in win)
    o['nectar'] = st.mean(f(r, 'bloom_nectar') + f(r, 'vine_nectar') for r in win)
    o['blooms_holding'] = st.mean(f(r, 'bloom_in_nectar') for r in win)
    o['foliage'] = st.mean(f(r, 'edible_foliage') for r in win)
    o['vt'] = st.mean(f(r, 'stands_vaulttree') for r in win); o['vines'] = st.mean(f(r, 'vines') for r in win)
    dd = {k: f(b, k) - f(a, k) for k in LEDGER}
    o['eggs_h'] = dd['larva_eggs_in'] / hours
    o['E_h'] = dd['larvae_emerged'] / hours
    o['f'] = o['eggs_h'] / o['A'] if o['A'] else 0
    exits = sum(dd[k] for _, k in FATES)
    for n, k in FATES: o['x_' + n] = dd[k] / exits if exits else 0
    o['s'] = o['x_emerg']
    o['leaf_h'] = dd['larva_leaf_eaten'] / hours
    o['sp_larva_h'] = dd['larva_eaten_seedporter'] / hours
    o['sp_larva_org_h'] = dd['larva_eaten_seedporter_organic'] / hours
    # The adults' intake (vitals rows are per minute) against what holding flowers could make
    # if drained (bloomcrown nectar_per_s 1e-4 per stand in daylight, ~half the day).
    V = [r for r in csv.DictReader(open(d + '/vitals/vitals.csv')) if r['lineage'] == 'bellwing' and w0 < f(r, 'minute') <= w1]
    o['bw_intake_h'] = sum(f(r, 'intake_organic') for r in V) / hours
    o['bloom_potential_h'] = o['blooms_holding'] * 1e-4 * 3600 * 0.5
    # Adult deaths in the window by cause, per adult-hour.
    L = [r for r in csv.DictReader(open(d + '/vitals/life.csv')) if r['lineage'] == 'bellwing']
    died = [r for r in L if r['died_minute'] and w0 < float(r['died_minute']) <= w1]
    ah = o['A'] * hours
    causes = C.Counter(r['cause'] for r in died)
    o['mu_a'] = len(died) / ah if ah else 0
    for c in ['killed_by_seedporter', 'killed_by_lanternjaw', 'killed_by_chorister', 'starved', 'aged', 'drowned']:
        o['mu_' + c.replace('killed_by_', 'k_')] = causes.get(c, 0) / ah if ah else 0
    ages = [float(r['died_minute']) - float(r['born_minute']) for r in died if r['born_minute'] and r['origin'] == 'born']
    o['age_death_min'] = st.median(ages) if ages else float('nan')
    o['R0'] = o['f'] * o['s'] / o['mu_a'] if o['mu_a'] else float('nan')
    o['A_star'] = o['E_h'] / o['mu_a'] if o['mu_a'] else float('nan')
    o['tau_L_h'] = o['L'] / o['eggs_h'] if o['eggs_h'] else float('nan')
    return o

KEYS = ['A', 'A_min', 'A_max', 'L', 'L_vt', 'eggs_h', 'f', 'E_h', 's', 'x_bg', 'x_sp', 'x_brw', 'x_starv', 'x_host',
        'tau_L_h', 'mu_a', 'mu_k_seedporter', 'mu_k_lanternjaw', 'mu_k_chorister', 'mu_starved', 'mu_aged',
        'age_death_min', 'R0', 'A_star', 'nectar', 'blooms_holding', 'bw_intake_h', 'bloom_potential_h', 'leaf_h', 'foliage', 'sp_larva_h', 'sp_larva_org_h',
        'SP', 'LJ', 'vt', 'vines']

def main():
    ap = argparse.ArgumentParser(); ap.add_argument('job'); ap.add_argument('--stage', default='full')
    ap.add_argument('--arms', default='main,branch'); ap.add_argument('--seeds', default='1-8')
    ap.add_argument('--win', default='240,480'); a = ap.parse_args()
    w0, w1 = map(float, a.win.split(','))
    print(f'# {a.job} stage {a.stage} window m{w0:g}-{w1:g} (mu_chorister = Veilhound kills)')
    for arm in a.arms.split(','):
        res = {}
        for s in seeds_of(a.seeds):
            d = f'{a.job}/{a.stage}/{arm}/s{s}'
            if os.path.exists(d + '/census.csv'):
                o = read_seed(d, w0, w1)
                if o: res[s] = o
        if not res: print(f'## {arm}: no runs reach m{w1:g}'); continue
        print(f'## {arm}: seeds {sorted(res)}')
        print(f"{'key':18s}" + ''.join(f'{"s"+str(s):>9s}' for s in sorted(res)) + f'{"median":>9s}')
        for k in KEYS:
            v = [res[s][k] for s in sorted(res)]
            print(f'{k:18s}' + ''.join(f'{x:9.4g}' for x in v) + f'{st.median(v):9.4g}')

if __name__ == '__main__':
    main()
