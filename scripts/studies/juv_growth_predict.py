#!/usr/bin/env python3
"""Food-replete mean-field budget, not a simulated world or empirical forecast."""
import argparse
import math
import tomllib
from pathlib import Path

NAMES = ['littershredder', 'frondgrazer', 'lanternjaw', 'capgnawer', 'loftstrider',
         'ripple-snail', 'bellwing', 'seedporter', 'Veilhound', 'tree-guard colony', 'colonist']
# Food indices in the existing config representation; mineral density assumptions
# are explicit below, rather than fitted to the desired population outcome.
FOOD = [0, 3, 2, 1, 3, 4, 5, 6, 2, 0, 6]
MINERAL = [.02, .02, .05, .05, .02, .02, 0., .02, .05, .02, .02]


def budget(p, food, mineral, exponent, floor):
    c, gut = p['core'], p['gut']
    b0, adult, maximum = c['body_min'], c['birth_body'], c['body_max']
    # Constant full stomach, food available, full cruise, no brood before maturity.
    y = min(p['yield_by_food'][food], mineral / c['n_tissue'])
    q = y * gut['stomach_k'] * gut['full_tolerance'] / gut['digestion_s'][food]
    upkeep = c['maintenance_per_s'] + p['motor_respiration_per_s']
    gmax, cap = c['growth_max_per_s'], c['reserve_cap']
    time, fraction_time = 0., 0.
    fractions = []
    for i in range(2000):
        db = (adult - b0) / 2000
        b = b0 + (i + .5) * db
        surplus = b * (q * (b / maximum) ** (exponent - 1) - upkeep)
        if surplus <= 0 or gmax <= 0:
            return math.inf, math.nan, (math.nan, math.nan)
        # S = G * (1 + cap*f), G = gmax * (f-floor)/(1-floor).
        # The second factor pays for the reserve that accompanies added body.
        lo, hi = floor, 1.
        for _ in range(50):
            f = (lo + hi) / 2
            spent = gmax * (f - floor) / (1 - floor) * (1 + cap * f)
            if spent < surplus:
                lo = f
            else:
                hi = f
        f = (lo + hi) / 2
        growth = gmax * (f - floor) / (1 - floor)
        dt = db / growth
        time += dt
        fraction_time += f * dt
        fractions.append(f)
    return time / 3600, fraction_time / time, (min(fractions), max(fractions))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('folder', type=Path)
    args = ap.parse_args()
    params = tomllib.loads((args.folder / 'params-tip.toml').read_text())['fauna']['founders']
    defaults = tomllib.loads((args.folder / 'params-default.toml').read_text())['fauna']['founders']
    lines = ['# Juvenile growth prediction — written before study submission', '',
             'Scope: food-replete mean-field budget on the resolved wide preset, not a field forecast.',
             'Main and tip differ only by the requested reserve-floor/gut defaults; wide already sets',
             'e=0.75 for littershredder, capgnawer, and ripple-snail. Other baseline exponents are 1.', '',
             'Let B be structure, c reserve_cap, f reserve fraction, g the growth cap.',
             'Food-replete tissue income I = min(food yield, food N / tissue N) × stomach_k ×',
             'full_tolerance × B × (B/body_max)^(e−1) / digestion_s. Food N assumptions:',
             'litter/foliage/film/fruit 0.02; cap/carrion 0.05. Maintenance plus full-cruise motor',
             'costs U = (maintenance_per_s + motor_respiration_per_s) × B.',
             'Solve I−U = G(1+c f), G = g(f−floor)/(1−floor), clipping f at 1.',
             'Integrate dB/G from body_min to birth_body. f is a local equilibrium approximation:',
             'the c B df/dB transient, initial buffer refill, milk, riders, sleep, food gaps,',
             'N-pool delays, and mortality are omitted. Fuel paying upkeep can relax the tissue',
             'budget; this is a transparent favorable-food yardstick, not a maturation guarantee.', '',
             '| Lineage | old mean reserve | new mean reserve (range) | old→new hours to breeding size |',
             '| --- | ---: | ---: | ---: |']
    for i, (name, p) in enumerate(zip(NAMES, params)):
        if i in (6, 9, 10):
            reason = {6: 'N/A: larval clock; emerges at body_max, so no animal juvenile growth',
                      9: 'N/A: worker colony uses its own worker production phase',
                      10: 'hypothetical only; no births or founders in this preset'}[i]
            if i != 10:
                lines.append(f'| {name} | N/A | N/A | {reason} |')
                continue
        old = budget(p, FOOD[i], MINERAL[i], .75 if i in (0, 3, 5) else 1., 0.)
        new = budget(p, FOOD[i], MINERAL[i], .75, .5)
        note = ' (hypothetical; births disabled)' if i == 10 else ''
        lines.append(f'| {name} | {old[1]:.3f} | {new[1]:.3f} ({new[2][0]:.3f}–{new[2][1]:.3f}) | {old[0]:.2f}→{new[0]:.2f}{note} |')
    lines += ['', 'Newborn/adult absolute full-gut throughput and uncapped bite-demand ratios:',
              '`r^0.75`, r=body_min/body_max. Per-body boost against e=1 is `r^−0.25`.',
              'Adults at body_max have factor 1 exactly. The stomach remains k×B and caps each bite.', '',
              '| Lineage | code-default ratio | wide ratio | default per-body boost |',
              '| --- | ---: | ---: | ---: |']
    for name, p, d in zip(NAMES, params, defaults):
        r = p['core']['body_min'] / p['core']['body_max']
        dr = d['core']['body_min'] / d['core']['body_max']
        lines.append(f'| {name} | {dr**.75:.6f} | {r**.75:.6f} | {dr**(-.25):.3f}× |')
    lines += ['', 'Bellwing ratios at body_min are hypothetical: current larvae emerge at body_max',
              '(larva.emerge_body_fraction=1). Colony ratio is its core table, not its custom feeding phase.',
              'Colonists do not reproduce. All theoretical newborn demands remain below adult demands;',
              'the largest per-body boost is 2.783× for the colony table, 2.115× among mobile animals.', '',
              'Prediction: growing animals retain roughly half-full reserves between food gaps; reserve',
              'p10 can still fall below half because upkeep is allowed to spend the buffer. Food-replete',
              'maturation changes by the table above, while food-limited animals may stall. Reduced juvenile',
              'starvation is expected only if the problem was reserve being consumed by structure.',
              'No population direction is guaranteed: more surviving young also consume more food.', '',
              'Roles check: this study makes no claim of a newly uncontrolled food stock. If litter/caps',
              'accumulate, examine littershredders/capgnawers; foliage/film/fruit losses implicate grazers,',
              'snails and seedporters. Compare stocks and access before tuning rates. Desired behavior',
              'must pay in the world; movement, feeding, births and kills earn no new reward here.', '',
              'The brief names a main-checkout output path; the explicit work-only-in-this-worktree',
              'instruction takes precedence. All prediction and study artifacts are under this folder.', '']
    (args.folder / 'prediction.md').write_text('\n'.join(lines))
    print('\n'.join(lines[16:30]))


if __name__ == '__main__':
    main()
