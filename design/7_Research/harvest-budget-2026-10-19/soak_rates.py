import csv, sys, statistics as st
J="/home/wrysk/wryskware/cubarium/runs/lab/1019-190345-colony-soak-b1df/continuation/colony"
cols=sys.argv[1].split(",")
a,b=float(sys.argv[2]),float(sys.argv[3])
for s in (1,2,3,4):
    rows=list(csv.DictReader(open(f"{J}/s{s}/census.csv")))
    ra=min(rows,key=lambda r:abs(float(r["sim_min"])-a)); rb=min(rows,key=lambda r:abs(float(r["sim_min"])-b))
    h=(float(rb["sim_min"])-float(ra["sim_min"]))/60
    out=[]
    for c in cols:
        try: va,vb=float(ra[c]),float(rb[c])
        except: out.append(f"{c}=?"); continue
        out.append(f"{c}={va:.4g}->{vb:.4g} (d/h {(vb-va)/h:.4g})")
    print(f"s{s} m{ra['sim_min']}->{rb['sim_min']}: "+"; ".join(out))
