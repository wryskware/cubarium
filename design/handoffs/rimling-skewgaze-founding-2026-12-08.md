---
status: findings
date: 2026-12-08
---

# The rimling and the skewgaze in fresh worlds, 15 days (12-08)

Two runs at main 61796a7a2 (rimling, skewgaze and their arrival merged), freshly founded with the app's defaults,
15 world days of 12 minutes, CPU only. Neither world founds the skewgaze: it arrives when the rimlings it could take
would feed one pair. Arrival is checked daily (`fauna.founding.arrival.check_days` 1.0) and the skewgaze comes
when a check finds enough food and the next check a day later still does (`sustain_days` 1.0) and a crowned
vaulttree is free.

## Terrarium (the small test world)

- The rimling arrives about day 2 and grows. Day 15: 387 eggs, 108 young, 273 landed adults.
- Predation holds it, not food: seedporters take about 194 rimlings an hour, the lanternjaw about 11, the colony 0.
  Its leaf supply (2 % of all leaf) is 18.97 kg a year against the 1 kg a year its founding cohort needs.
- No skewgaze. Rimling emergence 0.532 kg a year x the hunters' 25 % take share feeds 0.38 pairs; a pair needs
  0.351 kg a year.

## The 512 map: WRONG CONFIG, do not cite for the game

**Correction (same day):** this run used `config/desktop/terrain-stack-512.toml`, which is NOT the game's 512 world.
The new-world picker founds `config/desktop/terrarium-512.toml` with the stacked terrain (`game/data/catalog.json`,
`w512`): that config turns the dry season on and founds seedporters (4), bellwings (36), capgnawers (6),
loftstriders (2), ripple-snails (8) and the Veilhound, none of which this run founded (it founded littershredders,
frondgrazers and lanternjaws only, and had no dry season). So "nothing eats the rimling on the 512 map" is an
artefact. A rerun on the game's config replaces this section. The numbers below describe that other config only.

(terrain-stack-512, seed 4009029148522639350, tropical_jungle)

- The rimling arrives at minute 24 (day 2) as 200 bodies and is still growing fast at day 15: 1171 eggs, 2832 young,
  502 landed. It eats 1.13 kg of leaf an hour, nearly all vine leaf; its 2 % share of all leaf is 144 kg a year.
- Almost nothing eats it: only the littershredder, frondgrazer and lanternjaw are founded there, and the colony took
  less than one head in total. Seedporters (its main predator on the terrarium) had not arrived by day 15.
- The skewgaze came within one check of arriving. The food it could take, kg a year, at each daily check from day 10
  (need 0.351): 0.494, 0.199, 0.308, 0.000, 0.406. Emergence comes in pulses, so a single day's window swings; day 14
  was ready and the run ended before the day-15 check that would have confirmed it.
- Pyramid over minutes 90 to 180: emergence 3435 heads (1.202 kg) a year, which at 25 % feeds 0.86 pairs.

Outputs: /build/scratch/RS-ARRIVAL/founding-15d/ (terrarium), /build/scratch/RS-VERIFY/out-512-15d/ (512 census and
pyramid.txt).
