#!/usr/bin/env python3
"""BW-CYCLE density dependence: per seed-hour bins (m120-480, both arms), regress the bellwing's
per-capita rates on density. Usage: bw_dd.py JOBDIR [--stage full]. A rate that falls (eggs per
adult, larval survival) or rises (adult deaths per adult) with density is a regulator."""
import sys, os, csv, glob, statistics as st
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bw_budget import census, f, at
job = sys.argv[1]; stage = sys.argv[2] if len(sys.argv) > 2 else 'full'
pts = []
for d in sorted(glob.glob(f'{job}/{stage}/*/s*')):
    if not os.path.exists(d + '/census.csv'): continue
    rows = census(d + '/census.csv')
    L = [r for r in csv.DictReader(open(d + '/vitals/life.csv')) if r['lineage'] == 'bellwing' and r['died_minute']]
    for m in range(120, 480, 60):
        a, b = at(rows, m), at(rows, m + 60)
        if not a or not b or f(b, 'sim_min') < m + 59: continue
        win = [r for r in rows if m <= f(r, 'sim_min') <= m + 60]
        A = st.mean(f(r, 'founders_bellwing') for r in win)
        Lv = st.mean(f(r, 'larvae_vine') + f(r, 'larvae_vaulttree') for r in win)
        dl = lambda k: f(b, k) - f(a, k)
        exits = sum(dl(k) for k in ['larva_died_background', 'larva_eaten_seedporter', 'larva_eaten_browser', 'larva_died_starved', 'larva_died_host', 'larvae_emerged'])
        died = [r for r in L if m < float(r['died_minute']) <= m + 60]
        pred = sum(1 for r in died if r['cause'].startswith('killed'))
        stv = sum(1 for r in died if r['cause'] == 'starved')
        pts.append(dict(A=A, L=Lv, f=dl('larva_eggs_in') / A if A else 0, mu=len(died) / A if A else 0, mu_pred=pred / A if A else 0,
                        mu_starv=stv / A if A else 0, x_starv=dl('larva_died_starved') / exits if exits else 0,
                        x_sp=dl('larva_eaten_seedporter') / exits if exits else 0, sp_h=dl('larva_eaten_seedporter')))
def slope(xs, ys):
    mx, my = st.mean(xs), st.mean(ys); sxx = sum((x - mx) ** 2 for x in xs)
    b = sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / sxx
    r = b * (sxx / sum((y - my) ** 2 for y in ys)) ** 0.5 if any(y != my for y in ys) else 0
    return mx, my, b, r
print(f'{len(pts)} seed-hours')
for x, y in [('A', 'f'), ('A', 'mu'), ('A', 'mu_pred'), ('A', 'mu_starv'), ('L', 'x_starv'), ('L', 'x_sp'), ('L', 'sp_h')]:
    mx, my, b, r = slope([p[x] for p in pts], [p[y] for p in pts])
    print(f'{y:9s} vs {x}: mean {my:.4g} at {x}={mx:.4g}; slope {b:.3g} per unit (elasticity {b*mx/my if my else 0:+.2f}), r {r:+.2f}')
