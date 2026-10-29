import csv,collections
def rd(p): return list(csv.DictReader(open(p)))
for arm in ['on','off']:
  S={'found':[], 'laid':[]}; night={'found':collections.Counter(),'laid':collections.Counter()}
  for s in '1234':
    rows=rd(f'{arm}_s{s}.eggs.csv'); first=set(r['serial'] for r in rows if r['minute']=='23')
    idx={(r['serial'],int(r['minute'])):r for r in rows}
    for r in rows:
      m=int(r['minute']); k='found' if r['serial'] in first else 'laid'
      if m%120==43: S[k].append(r)
      if m%120==43:
        nxt=[idx.get((r['serial'],m+20)), idx.get((r['serial'],m+40))]
        if all(nxt):
          n=night[k]; n['n']+=1
          h=[float(x['host_free_m'])<=0.75 for x in [r]+nxt]
          a=[float(x['nearest_adult_m'])>4 for x in [r]+nxt]
          n['H_pre']+=h[0]; n['H_any3']+=any(h); n['AH_pre']+=h[0] and a[0]; n['AH_any3']+=any(x and y for x,y in zip(h,a))
          h2=[float(x['host_free_m'])<=1.5 for x in [r]+nxt]; n['H15_any3']+=any(h2)
  for k,rs in S.items():
    n=len(rs); print(f'== {arm} {k} egg-dusks {n}')
    F=lambda r:int(r['footfall'])>=int(r['threshold'])
    for sup in [4,2,1,0.5,0]:
      line=[]
      for hr in [0.75,1.5,2.0,3.0]:
        p=sum(1 for r in rs if F(r) and float(r['nearest_adult_m'])>sup and float(r['host_free_m'])<=hr)/n
        line.append(f'host<={hr}: {p:.2f}')
      print(f'   suppress {sup} m: A pass {sum(1 for r in rs if float(r["nearest_adult_m"])>sup)/n:.2f} | F&A&H '+'  '.join(line))
    nn=night[k]; N=nn['n'] or 1
    print(f'   night window (pre, +20, +40 min samples; {N} egg-nights): H pre {nn["H_pre"]/N:.2f} any {nn["H_any3"]/N:.2f}; host<=1.5 any {nn["H15_any3"]/N:.2f}; A&H pre {nn["AH_pre"]/N:.2f} any {nn["AH_any3"]/N:.2f}')
