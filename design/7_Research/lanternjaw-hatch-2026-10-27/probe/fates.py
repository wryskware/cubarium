import csv,collections
def rd(p): return list(csv.DictReader(open(p)))
for arm in ['on','off']:
  tot=collections.Counter()
  for s in '1234':
    L=rd(f'{arm}_s{s}.ledger.csv'); e=L[-1]
    tot['buried']+=int(e['eggs_buried']); tot['laid']+=int(e['lj_laid']); tot['hatched']+=int(e['lj_hatched']); tot['lost']+=int(e['lj_lost']); tot['died']+=int(e['eggs_died'])-int(e['shore_dead']); tot['shore']+=int(e['shore_dead']); tot['dormant_end']+=int(e['dormant'])
    # per-dusk hatches vs predicted
    rows=rd(f'{arm}_s{s}.eggs.csv')
    pre=collections.defaultdict(list)
    for r in rows: pre[int(r['minute'])].append(r)
    line=[]
    for i in range(1,len(L)):
        m=int(L[i]['minute'])
        if m%120==63:
            d=int(L[i]['lj_hatched'])-int(L[i-1]['lj_hatched'])
            eg=pre.get(m-20,[])
            fah=sum(1 for r in eg if int(r['footfall'])>=int(r['threshold']) and float(r['nearest_adult_m'])>4 and float(r['host_free_m'])<=0.75)
            line.append(f"{m}:{d}/{len(eg)}e,{fah}FAH")
    print(arm,s,' '.join(line))
  print(arm,dict(tot))
