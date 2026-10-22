# COLONIST-BODY probe, 2026-10-21

Evidence, not decisions. The roadmap's P0 "colonist body spike" (`design/colony-sim-roadmap-2026-10-19.md` §5):
a colonist lineage (`Founder::Colonist`) placed by the god tool, then followed for 3 h on the wide world. The
question is Wrysk's: **how should the colonist's size and food be scaled?** Nothing here is tuned to make
colonists survive.

## The body as built

- Mass from the grazer's scale, by kilograms: 13 kg / 20 kg = `COLONIST_MASS_RATIO` 0.65 of the frondgrazer's
  org units. That gives body_max **292.5 org**, reserve cap 146 org, birth body 176. It is the "grazer scale"
  row of `design/7_Research/harvest-budget-2026-10-19.md` §2.
- Upkeep 0.067 per world day (2 h) per unit body. That is the frondgrazer's 0.06, Kleiber-adjusted (13/20)^−¼.
  It works out to **9.8 org/h** standing awake. The motor respiration (same rate per unit body at full effort)
  adds up to about the same again while walking.
- Gut by the GUT-MASS rule: stomach k 0.05 (14.6 org), τ = k·0.6/(7·upkeep) = 461 s. Diet fruit and carrion,
  both at yield 0.6.
- A grown colonist's size in the hunters' windows is 0.0325. The Veilhound's window is 0.137 and the
  lanternjaw's is 0.0525, so it is prey to both by size. The lanternjaw's list entry is not limited to
  juveniles.

## Budget (one colonist, then six)

| | org/h | source |
|---|---|---|
| colonist upkeep, awake standing → walking all day | 9.8 → ~20 | above |
| raw intake it needs at yield 0.6 | **~16–33** (call it 25) | upkeep / 0.6 |
| six colonists | **~100–200** | |
| the whole world's fruit set | 9.2–10.8 (stock ~4 standing) | harvest budget §1 |
| seedporters' fruit | 0.37–0.63 | harvest budget §1 |
| Veilhound pack's carrion | 150–260 | harvest budget §1 |
| one adult grazer carcass | ~560 org | harvest budget §1 |

- **Fruit:** one colonist needs ~2.5× the world's entire fruit set. Six need 10–20×. Fruit can feed none of
  them; at best it covers ≤ 10 % of six colonists' need.
- **Meat:** one adult grazer is ~22 colonist-hours of food. Six colonists would need ~0.2–0.35 grazers/h,
  against Veilhound kills of 1.4–2.2 grazers/h. Meat could feed them, but the colonist has **no rule that
  seeks a carcass**. Its forager (the seedporter's `FruitForager`) walks toward the fruit its cone sees. It
  eats carrion only when it stands at a carcass. Carcass-seeking, hunting and gathering are P1 colony jobs.
- **Stores:** reserve 146 org plus a full arrival stomach. At ~15 org/h that lasts about 10 h before the
  reserve is gone. So **3 h cannot starve anyone**.

## Prediction (written before the run)

Per seed, six colonists, sim minutes 30 → 210:
1. **Alive:** none starve. Any deaths come from predators or drowning: **0–2 per seed**, killed by the
   Veilhound pack (it already takes 1.4–2.2 grazers/h, and colonists sit well inside its window). A
   lanternjaw kill at the shore is possible but rarer.
2. **Energy:** reserve share falls from 1.00 to **~0.65–0.85** (30–50 org spent of 146).
3. **Ate:** fruit **0–5 org** each over the 3 h; carrion **~0** unless a kill lands under one.
4. **Sleep:** 3 h is 1.5 world days. Expect **~0.6–1.2 h** asleep each (its rhythm: awake 0.9 by day,
   0.05 by night).
5. **Flights:** a few each, mostly from Veilhounds; 0 for a colonist the pack never passes.

If fruit intake is well above 5 org each, or reserves fall slower than 0.85, the upkeep or forage reading
above is wrong. In that case read `colonists.csv` before drawing the scale conclusion.

## The run

labd `command` jobs, one per seed 1–4, at the branch's commit. Each runs `voxel_census 3.5
config=…/terrarium-wide.toml seed=N threads=4 colonists=colonists.toml colonists_out={out}/colonists.csv
run={out}/run check_min=3 segment_min=20 keep=1`, at full fidelity. The job specs are `lab-seed*.toml` here.

What to read in each job's output dir (`runs/lab/<job-id>/<task>/`):
- `colonists.csv.summary.txt`: per colonist, alive or its cause of death, body, reserve, energy, wound,
  fruit and carrion eaten, hours asleep, flights by threat lineage. It also gives the lineage's exact books
  (`eaten_by_founder_food`) and its deaths by cause.
- `colonists.csv`: one row per colonist per minute, for the reserve curve and when each flight or death
  happened.
- `stdout.log`: the census row (colonist count per minute in the colonist column).
