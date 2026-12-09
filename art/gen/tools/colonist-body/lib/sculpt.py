"""Form both solids in the original bind frame; paint only exposed cells."""
import numpy as np
from rig import J,NAMES,PITCH,piv,unit,handframe

class Volume:
    def __init__(self,lo=(-34,0,-69),hi=(68,211,70)):
        self.lo=np.array(lo)
        self.hi=np.array(hi)
        self.field=np.full(self.hi-self.lo,1e3,np.float32)
        self.owner=np.full(self.field.shape,255,np.uint8)
    def region(self,lo,hi):
        lo=np.maximum(self.lo,np.floor(lo).astype(int)-2)
        hi=np.minimum(self.hi,np.ceil(hi).astype(int)+2)
        sl=tuple(slice(a,b) for a,b in zip(lo-self.lo,hi-self.lo))
        q=np.ogrid[tuple(slice(a,b) for a,b in zip(lo,hi))]
        return sl,[v.astype(np.float32)+.5 for v in q]
    def join(self,sl,f,bone,blend):
        old=self.field[sl]
        self.owner[sl][f<old]=NAMES.index(bone)
        h=np.maximum(0,blend-np.abs(f-old))
        old[:]=np.minimum(old,f)-h*h/(4*blend)
    def section(self,rows,bone,power=2.1,blend=1.8):
        # Vertical contours: height, fore centre, transverse centre, fore and transverse radii.
        y,x,z,rx,rz=np.array(rows).T
        sl,(xx,yy,zz)=self.region([min(x-rx),y[0]-blend,min(z-rz)],[max(x+rx),y[-1]+blend,max(z+rz)])
        cx,cz,dx,dz=[np.interp(yy,y,v) for v in (x,z,rx,rz)]
        f=((abs((xx-cx)/dx)**power+abs((zz-cz)/dz)**power)**(1/power)-1)*np.minimum(dx,dz)
        self.join(sl,np.maximum(f,np.maximum(y[0]-yy,yy-y[-1])),bone,blend)
    def tube(self,origin,frame,rows,bone,blend=1.6,power=2):
        # Profile along frame column 1; rows have station, cross-section offset and radii.
        t,x,z,rx,rz=np.array(rows).T
        pads=np.max(np.abs(frame)@np.array([max(abs(x)+rx),0,max(abs(z)+rz)]))
        ends=np.array([origin+frame[:,1]*v for v in (t[0],t[-1])])
        sl,q=self.region(ends.min(0)-pads-blend,ends.max(0)+pads+blend)
        v=[n-o for n,o in zip(q,origin)]
        u,a,w=[sum(n*c for n,c in zip(v,col)) for col in frame.T]
        cx,cz,dx,dz=[np.interp(a,t,v) for v in (x,z,rx,rz)]
        f=((abs((u-cx)/dx)**power+abs((w-cz)/dz)**power)**(1/power)-1)*np.minimum(dx,dz)
        self.join(sl,np.maximum(f,np.maximum(t[0]-a,a-t[-1])),bone,blend)
    def segment(self,a,b,profile,bone,scale=1):
        direction=unit(b-a)
        forward=unit(np.array([1,0,0])-direction*direction[0])
        frame=np.stack([forward,direction,unit(np.cross(direction,forward))],axis=1)
        length=np.linalg.norm(b-a)
        self.tube(a,frame,[(u*length,x,0,rx*scale,rz*scale) for u,x,rx,rz in profile],bone)

def body(build):
    man=build=='man'
    v=Volume()
    # The ribcage, belly and pelvis share a continuous contour.
    stations=[(106,-2,0,4,8),(109,-2,0,10,16),(113,-2.5,0,14,21),
              (119,-2.7,0,16,24),(125,-2,0,16,25.2),(131,-1,0,14.5,24.5),
              (138,.1,0,13.3,22.4),(145,.7,0,13.3,22.3),(153,1.3,.2,14.8,24.6),
              (162,1,.2,16.7,27.3),(171,.5,.3,17.1,29.8),
              (178,-.3,.5,15.8,30.4),(184,-2.1,.6,13.9,30.2),
              (188,-2.9,.8,12.3,28.8),(191,-2.3,1,11.2,24.8),
              (194,-1.5,1.2,9.0,15.4),(196,0,1.5,7.2,8.2)]
    if not man:
        hip=[2.1,3.0,4,4.1,3.5,2.4,-.6,-1.3,-1.7,-2.4,-2.5,-2.3,-2.3,-2,-1,-.3,0]
        depth=[0,.3,1,1.2,.5,.2,-.5,-1,-.7,.5,1.7,.7,-.4,-.5,-.5,0,0]
        stations=[(y,x+(1.4 if 161<y<178 else 0),z,rx+d,rz+h) for (y,x,z,rx,rz),h,d in zip(stations,hip,depth)]
    v.section(stations,'chest',2.18,2)
    v.section([(188,-.6,1.7,8.6,9.5),(194,.2,1.8,7.5,8.4),(200,1.1,2,7.0,7.6),
               (205,1.8,2.2,6.5,7),(208,2.3,2.3,5.4,6)],'neck',2.05,2.2)
    for s,sign in [('R',-1),('L',1)]:
        hip,knee,ankle=[piv('leg.'+part+'.'+s) for part in ('upper','lower','foot')]
        hy,ky,ay=hip[1],knee[1],ankle[1]
        def centre(y):
            x,z=[np.interp(y,[ay,ky,hy],[ankle[i],knee[i],hip[i]]) for i in (0,2)]
            return x,z
        leg=[]
        for y,xf,zf,depth,width in [
            (7,0,0,5.4,5.5),(12,.5,0,6.6,6.2),(17,.3,0,6.3,5.9),
            (23,0,0,5.9,5.6),(30,-.4,0,6.6,6.4),(39,-1.1,0,8.2,7.6),
            (50,-2.7,.3,10.5,9.2),(59,-2.5,.6,11.7,10.1),(66,-1.2,.4,10.6,9.1),
            (73,.1,.1,9.0,8.1),(ky,1.5,0,9.1,8.7),(ky+5,1.9,0,9.7,9.5),
            (90,1.9,.2,11.5,10.1),(99,1.6,.6,13.5,11.4),(108,.5,.8,15.1,12.4),
            (116,-1,.4,15,12.7),(122,-2,0,13.4,11.7),(127,-2,0,9,8.7),(130,-1.6,0,4.7,5.4)]:
            x,z=centre(y)
            factor=(1.07 if y>=95 else .94) if not man else 1
            leg.append((y,x+xf,z+sign*zf,depth*factor,width*factor))
        v.section(leg,'leg.upper.'+s,2.05,2.3)
        # Heel, waist of the foot, metatarsal pad and oblique grouped toes.
        x,z=ankle[[0,2]]
        rows=[(-9,0,0,3,3),(-7,0,0,6.2,5.6),(-3,1,0,7.3,6.9),(2,1,0,7.7,7.1),
              (7,1,0,6.5,6.8),(12,.4,-.3,5.1,7.6),(17,0,-.4,4.25,8.65),
              (20,-.05,-.7,3.6,8.2),(22,-.3,-.75,3.05,7.2),(24,-.5,-1.2,2.5,5.3)]
        # Frame columns are vertical, longitudinal and outboard.
        frame=np.array([[0,1,0],[1,0,0],[0,0,sign]])
        v.tube(np.array([x,3.4,z]),frame,rows,'leg.foot.'+s,2.2,2.25)
        for lateral,end,radius in [(-5.5,29.5,3.15),(-1.25,29.0,2.10),(2.0,27.3,1.85),
                                   (4.9,25.6,1.64),(7.1,23.5,1.42)]:
            v.tube(np.array([x,2.8,z+sign*lateral]),frame,
                   [(18,0,0,2.9,radius),(end-3,.2,0,2.9,radius),
                    (end-1,-.15,0,2.3,radius*.79),(end,-.45,0,1.25,radius*.49)],
                   'leg.foot.'+s,.65)
        sl,(fx,fy,fz)=v.region([x-6,0,z-11],[x+18,6,z+11])
        # A shallow medial arch leaves the heel and forefoot as the two ground contacts.
        arch=3.6*np.maximum(0,1-((fx-x-6)/11)**2)*np.clip((3.8-sign*(fz-z))/7,0,1)
        v.field[sl]=np.maximum(v.field[sl],arch-fy)
        a,b,c=[piv('arm.'+part+'.'+s) for part in ('upper','lower','hand')]
        scale=1 if man else .86
        v.segment(a,b,[(-.16,0,2,2),(-.11,0,6.6,7.1),(-.035,0,9.6,9.6),
            (.12,.25,10.8,10.5),(.26,.5,10.2,9.55),(.41,.9,9.3,8.6),(.63,.75,8.1,7.65),
            (.81,0,6.95,6.4),(.98,-.3,6.9,6.5),(1.09,0,5.8,5.5),(1.14,0,3.2,3.7)],'arm.upper.'+s,scale)
        v.segment(b,c,[(-.18,0,3.4,4.3),(-.07,0,6.2,6),(.08,.1,7.3,7.4),
            (.28,.4,7.6,7.5),(.48,.35,7,6.5),(.68,.1,6,5.2),(.90,0,4.95,4.5),
            (1.08,0,4.6,4.2)],'arm.lower.'+s,scale)
        frame=handframe(s)
        owner='arm.hand.'+s
        def hand(rows,blend=1.2):
            v.tube(c,frame,[(t,x,z,rx*(1 if man else .94),rz*(1 if man else .94)) for t,x,z,rx,rz in rows],owner,blend)
        hand([(-2,0,0,4.4,3.8),(1,0,0,4.8,3.9),(4,.3,0,6.3,4.15),
              (8,0,0,7,4),(11,-.3,-.3,6.7,3.5),(14,-.7,-.6,6.15,2.7),
              (16,-1,-.8,4.8,2.1)])
        for x,end in [(3.8,20.2),(.7,21.7),(-2.5,20.3),(-5.3,17.8)]:
            hand([(10,x,0,2.2,2.8),(14,x,-.65,2.25,2.7),
                  (end-2.2,x+.2,-1.65,1.95,2.2),(end,x+.3,-2.15,1.0,1.3)],.7)
        hand([(3,3.6,-1.2,2.5,2.7),(6,5.7,-1.65,3.3,3.1),(9,7.5,-2.35,2.8,2.8),
              (12,8.65,-3.2,2.35,2.45),(14.1,8.4,-3.7,1.65,1.7)],.8)
    occ=v.field<=0
    bone=np.where(occ,v.owner,255).astype('u1')
    coords=np.ogrid[tuple(slice(a,b) for a,b in zip(v.lo,v.hi))]
    x,y,z=[n+.5 for n in coords]
    trunk=bone==NAMES.index('chest')
    bone[trunk&(y<139)]=0
    bone[trunk&(y>=139)&(y<163)]=1
    legs=np.zeros_like(occ)
    for s in ('R','L'):
        h,k,f=[NAMES.index('leg.'+n+'.'+s) for n in ('upper','lower','foot')]
        leg=bone==h
        bone[leg & (y<J[k][1])]=k
        bone[leg & (y<15.5)]=f
        legs|=leg
    # A garment is paint on the six-neighbour boundary, including the underside of each hem.
    padded=np.pad(occ,1)
    interior=occ.copy()
    for axis in range(3):
        for side in (0,2):
            sl=[slice(1,-1)]*3
            sl[axis]=slice(side,side+occ.shape[axis])
            interior&=padded[tuple(sl)]
    skin=np.where(occ,1,0).astype('u1')
    shade=((y>195)&(x<-.9))|((y<5)&(x<6))|((y>112)&(y<119)&(abs(z)<7)&(x<-5))
    skin[occ&shade]=2
    outer=occ&~interior
    lateral=abs(z-.6)
    neckline=178.4+np.clip((1-x/12)*.5,0,1)*6.1+16*np.clip(lateral/15.8,0,1)**2
    armhole=np.interp(y,[157,165,171,179,188,196],[44,33.5,28,23.8,22,18])
    vest=(y>=137.5)&(y<neckline)&(lateral<armhole)
    # Keep the tank on the torso at the underarm, where the bind arm points away.
    vest &= trunk|((y>177)&(lateral<25))
    shorts=(y>=99.5+1.6*np.clip((abs(z)-12)/14,-1,1))&(y<134.5)&(trunk|legs)
    skin[outer&(vest|shorts)]=3
    assert not np.any((skin==3)&interior)
    at=np.nonzero(occ)
    box=tuple(slice(n.min(),n.max()+1) for n in at)
    lo=v.lo+np.array([i.start for i in box])
    return skin[box].copy(),bone[box].copy(),lo, int(outer.sum())
