---
status: findings
date: 2026-12-08
---

# The rimling and the skewgaze in fresh worlds (12-08)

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

## The game's 512 world, 30 days

The app's Square 512 world as the new-world picker founds it (`config/desktop/terrarium-512.toml` with the stacked
terrain, 512 x 256 x 512, dry season on), World 6's seed 4009029148522639350, main bba6e05a6 (before thirst), 30 world
days. An earlier 15-day run here used `terrain-stack-512.toml`, which is not the game's world (no dry season, three
founders); its "nothing eats the rimling" finding was an artefact and is dropped.

- The rimling arrives at minute 24 (day 2) as 2013 bodies and is not held. Day 15: 7390 eggs, 9097 young, 3259 landed.
  Day 30: 42650 eggs, 127449 young, 17214 landed. Over days 22.5 to 30 it eats 43.4 kg of leaf an hour, 39.2 of it
  vine leaf: 55 % of all vine leaf built. Its 2 % design share of all leaf is 318 kg a year; it is far past it.
- Its eaters over days 22.5 to 30, rimlings an hour: lanternjaw 1473 (0.53 kg), seedporter 129, colony 0.02,
  skewgaze 0. Seedporters took 49 in the first three days, then none until day 24.
- The skewgaze arrives at minute 120 (day 10) as one pair, takes a nest in a vaulttree and has 2 chicks at day 30,
  but catches no rimling in 20 days and delivers nothing to the nest. It hunts flying rimlings only; fliers were in
  the air in 68 of the 120 minutes after it came. Why it takes none is under study (2026-12-08).
- Frondgrazers 25, Veilhounds 5, loftstriders 2, seedporters 15, lanternjaws 113 at day 30. Pyramid:
  /build/scratch/RS-VERIFY/game512/out/pyramid.txt (minutes 270 to 360).

Outputs: /build/scratch/RS-ARRIVAL/founding-15d/ (terrarium), /build/scratch/RS-VERIFY/game512/out/ (game 512: census.csv,
pyramid.txt).
