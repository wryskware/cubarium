import csv,collections,statistics as st
def rd(p): return list(csv.DictReader(open(p)))
for arm in ['on','off']:
  cause=collections.Counter(); kill=collections.Counter(); ndusk=[]; orgs0=[]; vstart=[]
  ages_at_death=[]
  for s in '1234':
    rows=rd(f'{arm}_s{s}.eggs.csv')
    mins=sorted(set(int(r['minute']) for r in rd(f'{arm}_s{s}.ledger.csv')))
    by=collections.defaultdict(list)
    for r in rows: by[r['serial']].append(r)
    for ser,rs in by.items():
      rs.sort(key=lambda r:int(r['minute']))
      last=int(rs[-1]['minute']); i=mins.index(last)
      if i==len(mins)-1: fate='dormant_end'
      else:
        nxt=mins[i+1]
        # a dusk lies between last and nxt iff nxt%120==63
        lv=float(rs[-1]['viable_left_h']); lo=float(rs[-1]['org_over_min'])
        dt=(nxt-last)/60
        if lv<=dt: fate='died_viability'
        elif lo*(0.9706**dt)<1.0: fate='died_upkeep'
        elif nxt%120==63: fate='hatched?'
        else: fate='died_other'
      orgs0.append(float(rs[0]['org_over_min'])); vstart.append(float(rs[0]['viable_left_h'])+float(rs[0]['age_h']))
      dusks=[r for r in rs if int(r['minute'])%120==43]
      g=[]
      for r in dusks:
        F=int(r['footfall'])>=int(r['threshold']); A=float(r['nearest_adult_m'])>4; H=float(r['host_free_m'])<=0.75
        g.append((F,A,H))
      if fate.startswith('died'):
        ndusk.append(len(g)); ages_at_death.append(float(rs[-1]['age_h']))
        if not g: c='saw no dusk'
        elif any(all(x) for x in g): c='passed all >=1 dusk, lost the 2/3 draw or host moved'
        elif all(not x[0] for x in g): c='footfall short every dusk'
        elif all((not x[1]) for x in g if x[0]): 
            c='adult near at every dusk it had footfall' if all(not x[2] for x in g if x[0]) is False or True else ''
            c = 'adult near AND no host, every dusk' if all((not x[2]) for x in g if x[0]) else 'adult near every dusk (host there sometimes)'
        elif all((not x[2]) for x in g if x[0] and x[1]): c='no host within 0.75 m at its clear dusks (adult away)'
        else: c='mixed'
        cause[c]+=1
      kill[fate]+=1
  print('== colony_'+arm, dict(kill))
  for k,v in cause.most_common(): print('   ',v,k)
  print('   dusks seen by died eggs: median',st.median(ndusk),'mean',round(st.mean(ndusk),2),' age at death median h',round(st.median(ages_at_death),2))
  print('   org/min at first sight quartiles',[round(x,2) for x in st.quantiles(orgs0,n=4)],' viability total h quartiles',[round(x,2) for x in st.quantiles(vstart,n=4)])
