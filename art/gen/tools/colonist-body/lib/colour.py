"""sRGB <-> linear <-> CIELAB (D65) helpers for the skin-tone study."""
import numpy as np
M=np.array([[0.4124564,0.3575761,0.1804375],[0.2126729,0.7151522,0.0721750],[0.0193339,0.1191920,0.9503041]])
WP=np.array([0.95047,1.0,1.08883])
def hex_srgb(h): return np.array([int(h[i:i+2],16) for i in (0,2,4)])/255.0
def to_lin(c): c=np.asarray(c,float); return np.where(c<=0.04045,c/12.92,((c+0.055)/1.055)**2.4)
def to_srgb(l): l=np.clip(np.asarray(l,float),0,1); return np.where(l<=0.0031308,l*12.92,1.055*l**(1/2.4)-0.055)
def _f(t): return np.where(t>(6/29)**3,np.cbrt(t),t/(3*(6/29)**2)+4/29)
def _fi(t): return np.where(t>6/29,t**3,3*(6/29)**2*(t-4/29))
def lin_lab(l):
    xyz=(M@np.asarray(l,float).T).T/WP; f=_f(xyz)
    return np.stack([116*f[...,1]-16,500*(f[...,0]-f[...,1]),200*(f[...,1]-f[...,2])],-1)
def lab_lin(lab):
    lab=np.asarray(lab,float); fy=(lab[...,0]+16)/116; fx=fy+lab[...,1]/500; fz=fy-lab[...,2]/200
    xyz=np.stack([_fi(fx),_fi(fy),_fi(fz)],-1)*WP
    return (np.linalg.inv(M)@xyz.T).T
def hex_lab(h): return lin_lab(to_lin(hex_srgb(h)))
def lab_hex(lab):
    s=np.round(to_srgb(lab_lin(lab))*255).astype(int); return '%02x%02x%02x'%tuple(np.clip(s,0,255))
def lch(lab): lab=np.asarray(lab); return lab[0],float(np.hypot(lab[1],lab[2])),float(np.degrees(np.arctan2(lab[2],lab[1])))
