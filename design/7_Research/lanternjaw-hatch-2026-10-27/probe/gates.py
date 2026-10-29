import csv,sys,collections,glob,statistics as st
def rd(p): return list(csv.DictReader(open(p)))
for arm in ['on','off']:
    combos=collections.Counter(); n=0
    fails=collections.Counter()
    adult_d=[]; host_d=[]; ff=[]; th=[]
    founding=collections.Counter(); laid=collections.Counter()
    for s in '1234':
        rows=rd(f'{arm}_s{s}.eggs.csv')
        first=set(r['serial'] for r in rows if r['minute']=='23')
        for r in rows:
            if int(r['minute'])%120!=43: continue
            n+=1
            F=int(r['footfall'])>=int(r['threshold'])
            A=float(r['nearest_adult_m'])>4.0
            H=float(r['host_free_m'])<=0.75
            key=('F' if F else 'f')+('A' if A else 'a')+('H' if H else 'h')
            combos[key]+=1
            (founding if r['serial'] in first else laid)[key]+=1
            adult_d.append(float(r['nearest_adult_m'])); host_d.append(float(r['host_free_m']))
            ff.append(int(r['footfall'])); th.append(int(r['threshold']))
    print(f'== colony_{arm}: {n} egg-dusks (pre-dusk ckpt, 17 min before)')
    for k,v in combos.most_common(): print(f'  {k} {v} {v/n:.2f}')
    print('  founding',dict(founding)); print('  laid',dict(laid))
    print('  F pass',sum(1 for a,b in zip(ff,th) if a>=b)/n,'A pass',sum(1 for d in adult_d if d>4)/n,'H pass',sum(1 for d in host_d if d<=0.75)/n)
    q=lambda v:[round(x,2) for x in st.quantiles(v,n=4)]
    print('  footfall quartiles',q(ff),'threshold quartiles',q(th))
    print('  nearest adult quartiles',q([d for d in adult_d if d<1e9]), 'inf share',sum(1 for d in adult_d if d>1e9)/n)
    print('  host quartiles',q([d for d in host_d if d<1e9]))
