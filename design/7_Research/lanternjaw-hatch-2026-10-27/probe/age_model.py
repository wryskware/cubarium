# Laid eggs' gate shares by egg age, and the hatch-probability model over a viability draw
# (log-uniform median/2..median*2, one dusk per 2 h world day). Run from ../data.
import csv,collections
for arm in ['on','off']:
  b=collections.defaultdict(lambda: collections.Counter())
  for s in '1234':
    rows=list(csv.DictReader(open(f'{arm}_s{s}.eggs.csv'))); first=set(r['serial'] for r in rows if r['minute']=='23')
    for r in rows:
      if r['serial'] in first: continue
      k=min(int(float(r['age_h'])//2)*2,10)
      F=int(r['footfall'])>=int(r['threshold']); A=float(r['nearest_adult_m'])>4; h=float(r['host_free_m'])
      x=b[k]; x['n']+=1
      for hr in (0.75,2.0,3.0): x[hr]+= F and A and h<=hr
  print(arm,'laid eggs by age: F&A4&H(r) share')
  for k in sorted(b):
    x=b[k]; n=x['n']; print(f'   {k:2}-{k+2}h n {n:4} H0.75 {x[0.75]/n:.3f} H2 {x[2.0]/n:.3f} H3 {x[3.0]/n:.3f}')
  def ph(c,hr,vmed):
    lo,hi=vmed/2,vmed*2; tot=0;N=200
    for i in range(N):
      v=lo*(hi/lo)**((i+.5)/N); surv=1
      for d in range(int(v//2)+1):
        age=d*2+1
        if age>v: break
        x=b[min(int(age//2)*2,10)]; surv*=1-(c*x[hr]/x['n'] if x['n'] else 0)
      tot+=1-surv
    return tot/N
  for name,c,hr in [('today 0.75 m, c=.42',.42,0.75),('attach 2 m, c=.42',.42,2.0),('quest 3 m, c=2/3*.7',.467,3.0)]:
    print('   ',name,'p_h at 7.3 h: %.3f  at 14.6 h: %.3f'%(ph(c,hr,7.3),ph(c,hr,14.6)))
