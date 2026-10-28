import csv,collections,statistics as st
def rd(p): return list(csv.DictReader(open(p)))
for arm in ['on','off']:
  agg={'found':collections.Counter(),'laid':collections.Counter()}
  heard=collections.Counter(); hn=0; gone=0
  adl=[];hl=[]
  for s in '1234':
    rows=rd(f'{arm}_s{s}.eggs.csv'); mins=sorted(set(int(r['minute']) for r in rd(f'{arm}_s{s}.ledger.csv')))
    first=set(r['serial'] for r in rows if r['minute']=='23')
    by=collections.defaultdict(list)
    for r in rows: by[r['serial']].append(r)
    for ser,rs in by.items():
      rs.sort(key=lambda r:int(r['minute'])); k='found' if ser in first else 'laid'
      a=agg[k]; a['eggs']+=1
      last=int(rs[-1]['minute']); i=mins.index(last)
      if i<len(mins)-1 and mins[i+1]%120==63 and float(rs[-1]['viable_left_h'])>(mins[i+1]-last)/60: a['hatched']+=1
      for r in rs:
        if int(r['minute'])%120!=43: continue
        a['egg_dusks']+=1
        a['A']+= float(r['nearest_adult_m'])>4; a['H']+=float(r['host_free_m'])<=0.75; a['F']+=int(r['footfall'])>=int(r['threshold'])
        a['AH']+= float(r['nearest_adult_m'])>4 and float(r['host_free_m'])<=0.75
        if k=='laid': adl.append(float(r['nearest_adult_m'])); hl.append(float(r['host_free_m']))
      for r in rs:
        for t in r['heard_by'].split():
          n,c=t.split(':'); heard[n]+=int(c)
        gone+=int(r['heard_gone']); hn+=1
  for k,a in agg.items():
    d=a['egg_dusks']
    print(arm,k,'eggs',a['eggs'],'hatched',a['hatched'],'egg-dusks',d,'hatch/egg-dusk %.3f'%(a['hatched']/d),'F %.2f A %.2f H %.2f A&H %.2f'%(a['F']/d,a['A']/d,a['H']/d,a['AH']/d))
  print(arm,'laid: nearest adult quartiles',[round(x,2) for x in st.quantiles(adl,n=4)],'share <1m %.2f'%(sum(d<1 for d in adl)/len(adl)),' host quartiles',[round(x,2) for x in st.quantiles(hl,n=4)])
  T=sum(heard.values())+gone
  print(arm,'heard slots by lineage (all ckpts):',{k:round(v/T,3) for k,v in heard.most_common()},'gone %.3f'%(gone/T))
