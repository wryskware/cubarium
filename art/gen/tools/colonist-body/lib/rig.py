"""The bind skeleton and the rest and walk poses. All sculpt coordinates are forward/up/left fine cells."""
from pathlib import Path
import json,math,os
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
# Where a build writes (make.py sets it to the run folder).
WORK = Path(os.environ.get('BODY_ART_WORK', ROOT / '.work'))
PITCH = 1/256
SEC = .6
# The build's bind skeleton: skeleton-man.json or skeleton-woman.json beside the tool (skeleton.py made them).
DONOR = os.environ.get('BODY_DONOR', 'man')
_S = json.loads((ROOT / f'skeleton-{DONOR}.json').read_text())
D = {'names': np.array(_S['names']), 'parents': np.array(_S['parents']), 'joints_m': np.array(_S['joints_m'])}
NAMES = D['names'].tolist() + ['hold.R','hold.L']
PARENTS = D['parents'].tolist() + [NAMES.index('arm.hand.R'),NAMES.index('arm.hand.L')]
J = list(D['joints_m'] / PITCH)
def unit(v):
    return np.asarray(v) / np.linalg.norm(v)
def align(a,b):
    a,b=unit(a),unit(b)
    x,y,z=np.cross(a,b)
    k=np.array([[0,-z,y],[z,0,-x],[-y,x,0]])
    return np.eye(3)+k+k@k/(1+np.dot(a,b))
def rot(deg,axis=2):
    a=math.radians(deg)
    i,j=(axis+1)%3,(axis+2)%3
    m=np.eye(3); m[i,i]=m[j,j]=math.cos(a);m[j,i]=-math.sin(a);m[i,j]=math.sin(a)
    return m
def piv(name):
    return J[NAMES.index(name)]
# How far out from the body each arm hangs at rest (and through the walk, which swings it fore and aft about this):
# the upper arm's and the forearm's sideways lean, as sideways over down. The hands were sculpted for SCULPT_HANG
# (handframe; it sets the hold socket and the hand's shape in the bind pose). Each build hangs its arms out just far
# enough that its hands clear the coat (DRESS-INSTALL; the colonist-fit tool's glb.py checks it): the woman's wider
# hips and skirt need more than the man's. glb.py sets `hang` per body.
SCULPT_HANG=(.14,.025)
HANG={'man':(.22,.04),'woman':(.32,.1)}
hang=HANG.get(DONOR,HANG['man'])
def arms(s,h=None):
    side=1 if s=='L' else -1
    uz,lz=h or hang
    u,e,w=[piv('arm.'+part+'.'+s) for part in ('upper','lower','hand')]
    upper=align(e-u,[.015,-1,uz*side])
    lower=align(w-e,[.19,-1,lz*side])
    return upper,lower
def handframe(s):
    side=1 if s=='L' else -1
    lower=arms(s,SCULPT_HANG)[1]
    down=unit([.035,-1,-.065*side])
    fore=unit([1,.035,0])
    across=unit(np.cross(down,fore))*side
    return lower.T@np.stack([fore,down,across],axis=1)
for s in ('R','L'):
    J.append(piv('arm.hand.'+s)+handframe(s)@np.array([0,7.5,-.5]))
J=np.asarray(J)

def pose(t=None):
    local=np.tile(np.eye(3),(len(J),1,1))
    shift=np.zeros(3)
    offsets=np.zeros_like(J)
    if t is not None:
        t=t%1
        phase=math.tau*t
        # Lower the hips for contact; transfer weight laterally over the supporting foot.
        shift=np.array([0,-10.2-3.4*math.cos(2*phase),-1.65*math.sin(phase)])
        local[0]=rot(2.0*math.sin(phase),1)
        local[1]=rot(-1.5*math.sin(phase),1)@rot(-2.5)
        local[2]=rot(-3.5*math.sin(phase),1)
        local[3]=rot(2.5)@rot(2.2*math.sin(phase),1)
    for s in ('R','L'):
        up,low=arms(s)
        if t is not None:
            p=(t+(.5 if s=='L' else 0))%1
            a=math.tau*p
            up=rot(-17*math.cos(a))@up
            low=rot(9-23*math.cos(a))@low
            hip,knee,ankle=[piv('leg.'+part+'.'+s) for part in ('upper','lower','foot')]
            # During stance the sole travels backward one metre per second in model space.
            duty=.54
            half=SEC*duty/(2*PITCH)
            if p<=duty:
                x=half-SEC*p/PITCH
                lift=0
            else:
                u=(p-duty)/(1-duty)
                smooth=u*u*(3-2*u)
                x=-half+2*half*smooth-SEC*(1-duty)/PITCH*u*(1-u)*(1-2*u)
                lift=12*math.sin(math.pi*u)**2
            # Solve the physical ankle; translate the original high foot pivot to turn about it.
            heel=ankle.copy();heel[1]=13.5
            foot=rot(-7*math.sin(math.pi*(p-duty)/(1-duty))*math.sin(2*math.pi*(p-duty)/(1-duty)) if p>duty else 0)
            hip_world=J[0]+shift+local[0]@(hip-J[0])
            target=heel+np.array([x,lift,0])
            axis=unit(target-hip_world)
            fwd=unit(np.array([1.,0,0])-axis*axis[0])
            l1,l2=np.linalg.norm(knee-hip),np.linalg.norm(heel-knee)
            reach=np.linalg.norm(target-hip_world)
            assert reach < l1+l2+.001,(s,p,reach,l1+l2)
            adj=(l1*l1-l2*l2+reach*reach)/(2*reach)
            knee_world=hip_world+adj*axis+math.sqrt(max(0,l1*l1-adj*adj))*fwd
            thigh=align(knee-hip,knee_world-hip_world)
            shin=align(heel-knee,target-knee_world)
            offsets[NAMES.index('leg.foot.'+s)]=shin.T@(foot-shin)@(ankle-heel)
            local[NAMES.index('leg.upper.'+s)]=local[0].T@thigh
            local[NAMES.index('leg.lower.'+s)]=thigh.T@shin
            local[NAMES.index('leg.foot.'+s)]=shin.T@foot
        local[NAMES.index('arm.upper.'+s)]=up
        local[NAMES.index('arm.lower.'+s)]=up.T@low
    return local,shift,offsets
