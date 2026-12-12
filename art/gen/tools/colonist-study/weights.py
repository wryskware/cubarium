"""Keep adjacent limbs independent and let the two open coat fronts swing with the stride."""
import numpy as np


def ramp(a, b, x):
    t = np.clip((x-a)/(b-a),0,1)
    return t*t*(3-2*t)


def fitted(joints, lo):
    """Return a weight filter for the study's GLBs and the offline preview."""
    def refine(bones, points, weights):
        # Identify the parts incident on each lattice corner, before smoothing.
        pad = np.pad(bones,1,constant_values=255)
        kind = np.zeros(256,'B')
        kind[[5,6,7,11,12,13]] = 1
        kind[17] = 2
        mask = np.zeros(len(points),'B')
        for offset in np.ndindex(2,2,2):
            mask |= kind[pad[tuple((points+offset).T)]]
        x, y, z = (points+lo).astype('f').T
        y *= 123/joints[0,1]
        arm = (mask&1)!=0

        # Neighbours across the air gap at the hip and under the arm cannot
        # influence a hand. Fade back to the usual filter near the shoulder.
        arm_bones = [5,6,7,11,12,13]
        trunk_bones = [0,1,2,3,8,9,10,14,15,16,17,18]
        soften = ramp(137,150,y)
        weights[np.ix_(arm,trunk_bones)] *= soften[arm,None]
        weights[np.ix_(~arm,arm_bones)] *= soften[~arm,None]

        # At the bottom of the trousers each leg must bend independently. Blend
        # toward the pelvis at the seat and across the inseam near the crotch.
        sel = ~arm & (y<132)
        x, y, z = x[sel], y[sel], z[sel]
        panel = (mask[sel]&2)!=0
        over = ramp(117,132,y)
        ankle = ramp(7,23,y-.3*np.maximum(x-2,0))
        knee = ramp(51,79,y)
        width = 1+12*ramp(96,111,y)
        left = ramp(-width,width,z)
        swing = (1-ramp(91,122,y))*(1-.90*ramp(86,105,y)*(1-ramp(0,14,abs(z))))
        # The front corners travel with their thighs. The back follows less,
        # spreading the twist over its full width. Rejoin the hips near the belt.
        free = panel*(1-ramp(97,111,y))
        back = 1-ramp(-37,0,x)
        arc = 12+9*back
        follow = (1-ramp(91,122,y))*(1-.43*back)
        left += free*(ramp(-arc,arc,z)-left)
        swing += free*(follow-swing)
        knee[panel] = 1
        ankle[panel] = 1
        fitted_weights = np.zeros((len(y),weights.shape[1]),'f')
        fitted_weights[:,0] = (1-swing)*(~panel)
        fitted_weights[:,17] = (1-swing)*panel
        for root, side in [(8,1-left),(14,left)]:
            fitted_weights[:,root] = swing*side*knee
            fitted_weights[:,root+1] = swing*side*(1-knee)*ankle
            fitted_weights[:,root+2] = swing*side*(1-knee)*(1-ankle)
        old = weights[sel]
        weights[sel] = old * over[:,None] / old.sum(1,keepdims=True) + fitted_weights*(1-over[:,None])
    return refine
