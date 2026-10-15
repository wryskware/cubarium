#!/usr/bin/env python3
"""BW-CYCLE budget model: the bellwing's stage-structured steady state and approach.

Calibrated on the 8-h PROTEIN A/B branch arm (runs/lab/1014-031115-protein-a4ca, m240-480,
8 seeds, medians; bw_budget.py prints them):
  adults A0 33.5, larvae L0 256, eggs 199/h (f0 5.84 per adult-hour), emergence 7.75/h;
  larval exits per larva-hour: background 0.552, seedporter 0.117, starved 0.054,
  browser 0.0145, host 0.011; adult deaths per adult-hour: predation 0.145
  (Veilhound .046, lanternjaw .058, seedporter .040), starved 0.056, aged 0.020.
Density responses (bw_dd.py, 95 seed-hours, both arms): eggs per adult ~ A^-0.29, adult
predation per adult ~ A^-0.30 (predators saturate), seedporter larvae eaten ~ L^0.78.
Larvae: an Erlang chain of K stages over T = incubation + period; background death
mu0 + muc * L / L_ref (the crowding term, LARVA-CROWD); emergence corrected by c_s so the
calibration reproduces E0 (cohort merging and the starvation clock are not hazards).
Usage: bw_model.py  (prints the calibration, then the candidate table and time courses).
"""
import math

A0, L0, EGG0, E0 = 33.5, 256.0, 199.0, 7.75
F0 = EGG0 / A0
H_SP0, H_ST, H_BRW, H_HOST, MU_B0 = 0.117, 0.054, 0.0145, 0.011, 0.552
MU_P0, MU_ST, MU_AGE = 0.145, 0.056, 0.020
EF, EP, ESP = -0.29, -0.30, 0.78
INC_H = 183 / 3600
K = 12

def f_of(A): return F0 * (max(A, 1.0) / A0) ** EF
def mu_a(A, life_h=12.0): return MU_P0 * (max(A, 1.0) / A0) ** EP + MU_ST + MU_AGE * 12.0 / life_h
def h_sp(L): return H_SP0 * (max(L, 1.0) / L0) ** (ESP - 1)

def survive(h, T):
    """Erlang-K survival through T at a constant hazard h."""
    return (1 + h * T / K) ** -K

def steady_s(mu_b, L, T):
    return survive(mu_b + h_sp(L) + H_ST + H_BRW + H_HOST, T)

T0 = INC_H + 4.0
C_S = E0 / (EGG0 * steady_s(MU_B0, L0, T0))

def residence(h, T):
    """Mean larva-hours per egg in the chain (dead or emerged)."""
    stage = T / K; tot = 0.0; p = 1.0
    for _ in range(K):
        q = 1 / (1 + h * stage)  # stage survival (exponential stage of mean `stage`)
        tot += p * stage * q  # mean time in stage = stage/(1+h stage)
        p *= q
    return tot
R_C = L0 / (EGG0 * residence(MU_B0 + H_SP0 + H_ST + H_BRW + H_HOST, T0))

def equilibrium(period_h, mu0, muc, L_ref, life_h=12.0):
    """Solve A*, L* (bisection on A: R0(A) = 1)."""
    T = INC_H + period_h
    def r0(A):
        eggs = f_of(A) * A
        L = L0
        for _ in range(60):
            h = mu0 + muc * L / L_ref + h_sp(L) + H_ST + H_BRW + H_HOST
            L = 0.5 * L + 0.5 * R_C * eggs * residence(h, T)
        h = mu0 + muc * L / L_ref + h_sp(L) + H_ST + H_BRW + H_HOST
        s = C_S * survive(h, T)
        return f_of(A) * s / mu_a(A, life_h), L, eggs, s
    lo, hi = 1.0, 20000.0
    if r0(hi)[0] > 1: return None
    if r0(lo)[0] < 1: return 'extinct'
    for _ in range(80):
        mid = math.sqrt(lo * hi)
        if r0(mid)[0] > 1: lo = mid
        else: hi = mid
    R, L, eggs, s = r0(lo)
    return dict(A=lo, L=L, eggs=eggs, E=eggs * s, s=s, mu_a=mu_a(lo, life_h), R0_low=r0(A0)[0],
                mub=mu0 + muc * L / L_ref, sp_h=h_sp(L) * L, leaf_h=eggs * s * 0.775 / 1.0)

def course(period_h, mu0, muc, L_ref, hours=16.0, found_e=15.0, A_init=16.0, life_h=12.0, dt=1 / 60):
    """Time course from a founding: A_init adults and larvae sized to emerge found_e/h at the
    background rate (as larva::found does), staggered over T."""
    T = INC_H + period_h; st = T / K
    n = [0.0] * K
    for j in range(K):  # stage j: remaining time ~ (K - j - 0.5) * st
        n[j] = found_e * st * math.exp(mu0 * (K - j - 0.5) * st) / C_S
    A = A_init; out = []
    for i in range(int(hours / dt) + 1):
        L = sum(n)
        h = mu0 + muc * L / L_ref + h_sp(L) + H_ST + H_BRW + H_HOST
        flow = [x / st for x in n]
        E = flow[-1] * C_S
        eggs = f_of(A) * A
        new = n[:]
        new[0] += (eggs - flow[0] - h * n[0]) * dt
        for j in range(1, K): new[j] += (flow[j - 1] - flow[j] - h * n[j]) * dt
        n = [max(0.0, x) for x in new]
        A += (E - mu_a(A, life_h) * A) * dt
        if i % 60 == 0: out.append((i * dt, A, L, E))
    return out

if __name__ == '__main__':
    print(f'calibration: C_S {C_S:.3f}, R_C {R_C:.3f}; today R0 at A0 = {F0 * C_S * steady_s(MU_B0, L0, T0) / mu_a(A0):.3f}')
    base = equilibrium(4.0, MU_B0, 0.0, 1.0)
    print('today (period 4 h, mu_b 0.552/h, no crowding):', base if isinstance(base, str) or base is None else {k: round(v, 3) for k, v in base.items()})
    print('\nperiod  mu0/h  muc/h  L_ref | A*    L*    eggs/h  E/h   s      mu_b*  R0(A0)  SP/h')
    cands = []
    for period in [4.0, 3.0, 2.5, 2.0]:
        for mu0 in [0.10, 0.20, 0.30, 0.40]:
            for muc in [0.3, 0.6, 1.0, 1.5]:
                for L_ref in [500.0]:
                    e = equilibrium(period, mu0, muc, L_ref)
                    if isinstance(e, dict) and 80 <= e['A'] <= 200:
                        cands.append((period, mu0, muc, L_ref, e))
                        print(f"{period:5.1f}  {mu0:5.2f}  {muc:5.2f}  {L_ref:5.0f} | {e['A']:5.0f} {e['L']:5.0f} {e['eggs']:7.0f} {e['E']:5.1f} {e['s']:.3f}  {e['mub']:.3f}  {e['R0_low']:5.2f}  {e['sp_h']:5.1f}")
